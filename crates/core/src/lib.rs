//! The headless app core: all app behaviour, driven by events.
//!
//! It takes events in (audio, Send Plugins, displays, user actions) and puts a
//! scene description and persistence writes out, so it can be tested without
//! windows, a GPU or audio devices. This crate must not depend on platform, GPU
//! or audio-device code (checked by `scripts/check-headless-deps.sh`).
//!
//! Time comes in with every call as the time since the app started, so tests
//! drive the core with a fake clock.

mod activity;

/// Who designed Das-Meter, as the app's About and settings say.
pub const DESIGNED_BY: &str = "Designed by Punktmidi";
/// Where people can give something for Das-Meter, if they like it.
pub const DONATE_URL: &str = "https://paypal.me/forpunktmidi";

mod arrange;
pub mod curves;
pub mod displays;
pub mod docs;
pub mod layout;
pub mod library;
pub mod meters;
pub mod onboarding;
pub mod panes;
pub mod phase_scope;
pub mod presets;
pub mod quality;
pub mod scene;
pub mod settings;
pub mod sharing;
pub mod sources;
pub mod targets;
pub mod theme;
pub mod themes;
pub mod tonal_balance;
mod undo;

use std::time::Duration;

pub use curves::{Curves, ReferenceCurve};
pub use displays::{DisplayRef, Fingerprint, Screen};
pub use layout::{
    BarEnd, BarLayout, Display, Edge, LayoutMode, Place, Platform, PopOut, Rect, ScreenMode, Side,
    WindowKey,
};
pub use meters::{
    BandDisplay, BigReading, CepstrumMeterSettings, CursorReadout, CycleLength,
    GoniometerMeterSettings, LoudnessMeterSettings, LufsBar, MeterKind, MeterSettings, MeterView,
    NeedleDisplay, NeedleMeterSettings, OscilloscopeMeterSettings, PhaseScopeMeterSettings,
    QualityShown, SpectrogramMeterSettings, SpectrogramZoom, SpectrumColouring,
    SpectrumMeterSettings, SpectrumOverlay, SpectrumZoom, Steadiness, StereoBandsMeterSettings,
    StereoDrawing, StereometerMeterSettings, TunerDisplay, TunerMeterSettings, WaveformColouring,
    WaveformMeterSettings,
};
pub use onboarding::{Card, Onboarding};
pub use panes::{Direction, Divider, Node, SplitId, WindowLayout};
pub use phase_scope::{Fit, PhaseScopeView, ScopeOverlay, ScopeTrace};
pub use presets::{
    BuiltIn, MeterPreset, PresetData, PresetFile, PresetInfo, PresetOp, PresetScene, RoleColour,
    StoredSettings, ThemeRef,
};
pub use quality::{FileCheck, FileCheckState, FileFormat, QualityMeterSettings};
pub use scene::{
    ArrangeScene, BarSettingsScene, ChannelDisplay, Frame, Level, LoudnessDisplay, MeterMenu,
    MeterScene, MeterState, Note, OverlayScene, Scene, SendPluginItem, SourceItem, SourceLabel,
    WindowScene,
};
pub use settings::AppSettings;
pub use sources::{ListenTo, Pick, SendPlugin, SendPluginState, Timing};
pub use targets::{Target, TargetSong, Targets};
pub use theme::{Colour, LineWeight, Look, Palette, Role, Styling, Theme};
pub use themes::{Appearance, FileWrite, ThemeFile, ThemeInfo, ThemeScene};
pub use tonal_balance::{
    AB_MIN_REGION, AbScene, KeyChoice, OVERVIEW_POINTS, SongOverview, TargetPick, TargetScene,
    TargetSongInfo, TonalBalanceMeterSettings, TonalBalanceScene, TonalView, UploadScene,
};

use meters::Meter;
use presets::Presets;
use sources::Resolved;

/// How long a note such as "Output changed: reset" stays on screen.
pub const NOTE_DURATION: Duration = Duration::from_secs(3);

/// The default frame-rate cap: 60 fps.
pub const DEFAULT_FRAME_INTERVAL: Duration =
    Duration::from_nanos(1_000_000_000 / settings::DEFAULT_FRAME_RATE_CAP as u64);

/// Something that happened, fed into the core by the shell.
#[derive(Clone, Copy, Debug)]
pub enum Event<'a> {
    /// System Capture started delivering audio at this sample rate. When it was
    /// already running, the output device or its rate changed.
    CaptureStarted {
        sample_rate: u32,
    },
    /// System Capture couldn't start (or stopped); the reason is shown.
    CaptureFailed(&'a str),
    /// Interleaved stereo frames from the active Source, at its sample rate.
    Audio(&'a [f32]),
    /// Whether any of the app's windows can be seen (not minimised or covered).
    Visible(bool),
    /// The pointer moved to this point of a window (fractions, 0–1 from the
    /// top-left), or left it.
    Pointer(Option<(WindowKey, [f32; 2])>),
    /// The user tapped a Phase Scope's tempo: two or more taps in a row set it.
    TapTempo {
        meter: usize,
    },
    /// A Meter's settings changed. `meter` is its index in the window.
    SetMeter {
        meter: usize,
        settings: MeterSettings,
    },
    /// The user switched Listen to. The shell pauses System Capture while it
    /// is Send Plugins.
    SetListenTo(ListenTo),
    /// The Send Plugins the transport lists now, gone ones included. The shell
    /// sends this every few hundred milliseconds while listening to Send Plugins.
    SendPlugins(&'a [SendPlugin]),
    /// Interleaved stereo frames from one Send Plugin, at its sample rate,
    /// with where its DAW was at the first frame if it says.
    SendPluginAudio {
        id: u64,
        frames: &'a [f32],
        timing: Option<Timing>,
    },
    /// The user picked a Send Plugin for a Meter (its Source item, or its list).
    PickSendPlugin {
        meter: usize,
        id: u64,
    },
    /// The user picked a Phase Scope's Overlay Source (`None` removes it).
    PickOverlay {
        meter: usize,
        id: Option<u64>,
    },
    /// "Use for all Meters": every Meter takes the Send Plugin this one shows.
    UseForAllMeters {
        meter: usize,
    },
    /// The Source label on a Meter was switched on or off.
    ShowSourceLabel {
        meter: usize,
        shown: bool,
    },
    /// A click at this point of the window (fractions, 0–1 from the top-left).
    /// It closes an open menu; otherwise it picks from a "Pick a Send Plugin"
    /// list, or resets a Loudness Meter.
    Click {
        window: WindowKey,
        at: [f32; 2],
    },
    /// The left button went up at this point of the window: ends a box
    /// dragged over a Spectrum, which then zooms into it.
    Release {
        window: WindowKey,
        at: [f32; 2],
    },
    /// A right-click at this point: opens the menu of the Meter under it.
    OpenMenu {
        window: WindowKey,
        at: [f32; 2],
    },
    /// The Meter menu was closed without a click on the Meters.
    CloseMenu,
    /// The settings panel was opened or closed.
    ShowSettings(bool),
    /// Reset a Loudness Meter's integrated LUFS, LRA and maxima.
    ResetLoudness {
        meter: usize,
    },
    /// The app settings changed.
    SetApp(AppSettings),
    /// The display the window is on refreshes this many times a second: the
    /// highest frame-rate cap.
    DisplayRefreshRate(u32),
    /// The display the Bar is on: its whole and usable area.
    Display(Display),
    /// Dock the Bar to this edge (also after it was moved off one).
    SetEdge(Edge),
    /// The Bar was dragged off its edge (⌘-drag): its top-left corner to
    /// `to`, in logical px on screen.
    MoveBar {
        to: [f32; 2],
    },
    /// The Bar's thickness was dragged to this many logical pixels.
    SetBarThickness(f32),
    /// The divider after the Bar's `divider`-th Meter was dragged to `at`
    /// (0–1 along the Bar).
    MoveDivider {
        divider: usize,
        at: f32,
    },
    /// One end of the Bar was dragged to `at` logical px along its edge.
    MoveBarEnd {
        end: BarEnd,
        at: f32,
    },
    /// Take a Meter out of the Bar into its own window.
    PopOut {
        meter: usize,
    },
    /// Put a Pop-out's Meter back into the Bar or its pane (also when its window is closed).
    DockBack {
        meter: usize,
    },
    /// The user moved or resized a Pop-out.
    PopOutMoved {
        meter: usize,
        frame: Rect,
    },
    /// A Pop-out's Always on top was switched.
    SetPopOutOnTop {
        meter: usize,
        on_top: bool,
    },
    /// The Bar's screen button was pressed.
    CycleScreenMode,
    /// "Show over fullscreen apps" was switched.
    ShowOverFullscreen(bool),
    /// Switch between Bar mode and Window mode. Each keeps its own layout.
    SetMode(LayoutMode),
    /// Split the pane showing this Meter; the new pane gets a copy of it.
    SplitPane {
        meter: usize,
        direction: Direction,
    },
    /// Close the pane showing this Meter; its sibling takes the space.
    ClosePane {
        meter: usize,
    },
    /// A split's divider was dragged to `at` (0–1 across the window, along the
    /// split's direction).
    MoveSplit {
        split: SplitId,
        at: f32,
    },
    /// Add a Meter of `kind`, on default settings, next to this one: after it
    /// in the Bar, or in a pane split off it in Window mode.
    AddMeter {
        meter: usize,
        kind: MeterKind,
    },
    /// Take this Meter out of the Bar (the Bar keeps at least one).
    RemoveFromBar {
        meter: usize,
    },
    /// Show another kind of Meter in this Meter's pane, on default settings.
    AssignMeter {
        meter: usize,
        kind: MeterKind,
    },
    /// Arrange the Meters by dragging them (⌘Y, Window ▸ Arrange Meters), or stop.
    SetArranging(bool),
    /// A Meter was dragged onto another one in the same window.
    MoveMeter {
        meter: usize,
        onto: usize,
        place: Place,
    },
    /// Float on Top for whichever window the mode shows: the Bar's screen
    /// button, or Window mode's Always on top.
    ToggleOnTop,
    /// The user moved or resized Window mode's window.
    WindowMoved(Rect),
    /// The Theme files in the themes folder, read at launch and whenever the
    /// folder changes.
    ThemeFiles(&'a [ThemeFile]),
    /// The OS switched between light and dark.
    SystemAppearance(Appearance),
    /// Use these Themes (indexes into the scene's list): the same one twice,
    /// or a light/dark pair that follows the system.
    ChooseTheme {
        light: usize,
        dark: usize,
    },
    /// Copy a Theme into an editable one and use it.
    DuplicateTheme {
        theme: usize,
    },
    /// Rename a Theme from the themes folder.
    RenameTheme {
        theme: usize,
        name: &'a str,
    },
    /// Edit one colour role of a Theme from the themes folder.
    SetThemeColour {
        theme: usize,
        role: Role,
        colour: Colour,
    },
    /// Edit a Theme's styling.
    SetThemeStyling {
        theme: usize,
        styling: Styling,
    },
    /// The curves folder's files: its Reference curves.
    CurveFiles(&'a [ThemeFile]),
    /// Save a Spectrum's long-term average as a Reference curve with this
    /// name (over one of the same name), and show it on that Spectrum.
    SaveReferenceCurve {
        meter: usize,
        name: &'a str,
    },
    /// Show a Reference curve on a Spectrum, or (`None`) none.
    ShowReferenceCurve {
        meter: usize,
        name: Option<&'a str>,
    },
    /// Start a Spectrum's long-term average, or a Tonal Balance Meter's
    /// average, over.
    ResetLongTerm {
        meter: usize,
    },
    /// The targets folder's files: its Targets.
    TargetFiles(&'a [ThemeFile]),
    /// Compare a Tonal Balance Meter with a Target, or (`None`) none.
    ChooseTarget {
        meter: usize,
        name: Option<&'a str>,
    },
    /// A Tonal Balance Meter starts (over) learning a song by playing.
    LearnSong {
        meter: usize,
    },
    /// Stop learning without keeping anything.
    CancelLearning {
        meter: usize,
    },
    /// End learning: add what was heard since Learn to the Target called
    /// `target` (made if there's none) as `song`, and compare with it.
    AddLearnedSong {
        meter: usize,
        target: &'a str,
        song: &'a str,
    },
    /// Add songs analysed from files to a Target (made if there's none),
    /// and compare the Meter with it.
    AddTargetSongs {
        meter: usize,
        target: &'a str,
        songs: &'a [TargetSong],
    },
    /// Remove a Target's song by its place in the list.
    RemoveTargetSong {
        target: &'a str,
        song: usize,
    },
    /// Freeze a Tonal Balance Meter's curve as a ghost, or let it go.
    FreezeTonalBalance {
        meter: usize,
    },
    /// A/B listening on a Tonal Balance Meter: B plays its picked song (the
    /// shell plays it) and pauses its average; A is the mix again.
    ListenB {
        meter: usize,
        b: bool,
    },
    /// The part of B's song to loop, in seconds, or (`None`) all of it.
    AbRegion {
        meter: usize,
        region: Option<(f32, f32)>,
    },
    /// A song's waveform, read from its file (by the shell).
    AbOverview {
        file: &'a str,
        overview: &'a SongOverview,
    },
    /// B's song as the player plays it, gain-matched to the mix (interleaved
    /// stereo at `sample_rate`), for Spectrums showing B.
    BAudio {
        frames: &'a [f32],
        sample_rate: u32,
    },
    /// Where B is in its song, in seconds, while it plays (from the shell).
    AbPosition {
        meter: usize,
        seconds: Option<f32>,
    },
    /// How the files being analysed for a Tonal Balance Meter are getting
    /// on, or (`None`) that it's over.
    UploadProgress {
        meter: usize,
        progress: Option<&'a UploadScene>,
    },
    /// A file being checked on a Quality Meter (or what was found) in place
    /// of what plays, or (`None`) what plays again.
    CheckFile {
        meter: usize,
        check: Option<&'a FileCheck>,
    },
    /// Compare a file (its name and summary) in place of a Tonal Balance
    /// Meter's live Source, or (`None`) the Source again.
    CompareFile {
        meter: usize,
        file: Option<(&'a str, &'a dasmeter_analysis::tonal_balance::Summary)>,
    },
    /// Override one colour role on one Meter, or (`None`) go back to the Theme's.
    SetOverride {
        meter: usize,
        role: Role,
        colour: Option<Colour>,
    },
    /// The presets folder's files and `settings.toml` (`None` if there is
    /// none: first launch), read at launch. Opens the last used Preset.
    PresetFiles {
        files: &'a [PresetFile],
        settings: Option<&'a str>,
    },
    /// Switch to the Preset at this index in the list.
    SwitchPreset {
        index: usize,
    },
    /// Cmd/Ctrl+1–9: the n-th Preset in list order.
    PresetShortcut {
        number: usize,
    },
    /// Back to the current Preset as it was opened.
    RevertPreset,
    /// ⌘Z: the last change to the Preset or its Themes taken back.
    Undo,
    /// ⇧⌘Z: the last change taken back made again.
    Redo,
    /// The current state as a new Preset, which becomes current.
    SavePresetAsNew,
    DuplicatePreset {
        index: usize,
    },
    RenamePreset {
        index: usize,
        name: &'a str,
    },
    /// Move a Preset to the trash (the last readable one stays).
    DeletePreset {
        index: usize,
    },
    /// Move a Preset in the list.
    MovePreset {
        from: usize,
        to: usize,
    },
    /// A built-in Preset's copy back to this version's built-in.
    ResetPreset {
        index: usize,
    },
    /// A `.dasmeter-preset` file's contents to import: from the menu, a drop
    /// or the OS opening one. The app switches to it; a bad file changes nothing.
    ImportPreset(&'a str),
    /// The displays, whenever they change: their areas, which monitor each
    /// is, and which is the main one.
    Screens(&'a [Screen]),
    /// Keep here: every window that's away from its missing display adopts
    /// where it is now.
    KeepHere,
    /// Show a quiet note from the shell (an update, the Send Plugin refreshed).
    ShowNote(Note),
    /// Start listening (the welcome card, or a Meter's button): System
    /// Capture may run from now on.
    StartListening,
    /// ✕ on the welcome card: nothing is captured until Start listening.
    CloseWelcome,
    /// Help ▸ Show welcome.
    ShowWelcome,
    /// ✕ (or a button) on the silence hint or the Send Plugin note.
    CloseCard,
    /// Show in Dock (macOS; on by default).
    SetShowInDock(bool),
    /// Launch at login (off by default, never prompted for).
    SetLaunchAtLogin(bool),
    /// Windows: the user switched to a virtual desktop the Bar isn't on.
    DesktopWithoutBar,
    /// The update check ran at this time (seconds since the Unix epoch). It's
    /// kept in `settings.toml`, so a relaunch doesn't check again that day.
    UpdateChecked {
        at: u64,
    },
}

/// What the shell should do next.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Decision {
    /// Draw [`AppCore::scene`] now.
    Draw,
    /// Draw nothing. Ask again at `until` (time since start), or on the next
    /// event if `None`: the scene has settled.
    Sleep { until: Option<Duration> },
}

/// System Capture's state.
enum Capture {
    Starting,
    Failed(String),
    Live,
}

/// A Meter with its Source.
struct MeterSlot {
    meter: Meter,
    /// The Send Plugin the user picked. Kept while on System Capture.
    pick: Option<Pick>,
    show_source_label: bool,
    /// This Meter's own colours for single roles, over the Theme's.
    overrides: Vec<(Role, Colour)>,
    /// The Reference curve a Spectrum shows, or the Target a Tonal Balance
    /// Meter compares with, by name; kept while it's missing.
    reference: Option<String>,
    /// On Send Plugins: the ID and sample rate of the Send Plugin whose audio
    /// the analyser has, and when it was last fed (audio or idle silence).
    showing: Option<Showing>,
    /// A Phase Scope's Overlay Source pick. Never followed by other Meters.
    overlay: Option<Pick>,
    /// The ID of the Overlay Source whose audio the Phase Scope takes.
    overlay_showing: Option<u64>,
    /// A/B on a Tonal Balance Meter: its song plays (B). Not saved.
    listening_b: bool,
    /// A/B: the song the region and position below are for, the part of it
    /// B loops (seconds), and where B is in it.
    ab_song: Option<String>,
    ab_region: Option<(f32, f32)>,
    ab_position: Option<f32>,
    /// How lit it is: dims in silence in the Smooth Look.
    activity: activity::Activity,
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct Showing {
    id: u64,
    sample_rate: u32,
    fed_at: Duration,
}

/// Most silence fed at once for an idle Send Plugin, in seconds: enough for
/// every Meter to fall quiet, however long the gap since the last feed.
const MAX_IDLE_FEED_SECONDS: f64 = 1.0;

/// The app core. Owns Listen to, the Send Plugin picks and the Meters with their analysers.
pub struct AppCore {
    listen_to: ListenTo,
    capture: Capture,
    /// The Send Plugins last listed by the transport.
    send_plugins: Vec<SendPlugin>,
    meters: Vec<MeterSlot>,
    pointer: Option<(WindowKey, [f32; 2])>,
    /// A box being dragged over a Spectrum: its window, its Meter and where
    /// it started, as fractions of the plot.
    dragging: Option<(WindowKey, usize, [f32; 2])>,
    /// Set while the Meters are being arranged.
    arranging: Option<arrange::Arranging>,
    platform: Platform,
    mode: LayoutMode,
    layout: BarLayout,
    window: WindowLayout,
    /// The main display, for the Bar's default place.
    display: Option<Display>,
    /// Every display, as the shell last reported them.
    screens: Vec<Screen>,
    /// Windows the user put where they are: they stay there, even part-way
    /// off a display, as any window can. The others (just opened, or their
    /// display changed) are kept inside theirs.
    loose: Vec<WindowKey>,
    note_until: Option<Duration>,
    note: Note,
    /// When the current stretch of silence began, if it's silent now.
    silent_since: Option<Duration>,
    /// The Meters have settled in silence: silent blocks are skipped.
    quiet: bool,
    /// First launch: the welcome card and the hints.
    onboarding: Onboarding,
    visible: bool,
    app: AppSettings,
    /// The display's refresh rate, once the shell says it.
    refresh_rate: Option<u32>,
    menu: Option<MeterMenu>,
    settings_open: bool,
    themes: themes::Themes,
    curves: curves::Curves,
    targets: targets::Targets,
    /// A/B: each song's waveform read so far, by file.
    ab_overviews: std::collections::HashMap<String, std::sync::Arc<SongOverview>>,
    /// Files being analysed for Tonal Balance Meters, by Meter.
    uploads: Vec<(usize, UploadScene)>,
    presets: Presets,
    /// System Capture's rate, to start Meters a Preset brings.
    capture_rate: Option<u32>,
    /// Something a Preset saves changed; it's saved at `save_after`.
    touched: bool,
    save_after: Option<Duration>,
    /// Something happened since the last scene was built.
    changed: bool,
    /// The scene last handed to the shell, and when.
    drawn: Option<Scene>,
    drawn_at: Option<Duration>,
    /// The scene drawn last is new and its frame isn't drawn yet: when it
    /// is, [`AppCore::retime`] counts the next frame from then.
    fresh: bool,
    taps: phase_scope::Taps,
    /// Undo and Redo.
    history: undo::History,
}

impl Default for AppCore {
    fn default() -> Self {
        AppCore::new()
    }
}

impl AppCore {
    /// The default layout: one window with a row of Waveform, Spectrum,
    /// Stereometer and Loudness Meter, all on default settings.
    pub fn new() -> AppCore {
        AppCore::with_meters(vec![
            MeterSettings::Waveform(WaveformMeterSettings::default()),
            MeterSettings::Spectrum(SpectrumMeterSettings::default()),
            MeterSettings::Stereometer(StereometerMeterSettings::default()),
            MeterSettings::Loudness(LoudnessMeterSettings::default()),
        ])
    }

    /// One window with these Meters in a row, left to right.
    pub fn with_meters(meters: Vec<MeterSettings>) -> AppCore {
        let platform = Platform::current();
        AppCore {
            platform,
            mode: LayoutMode::Bar,
            window: if meters.len() == 4 {
                WindowLayout::mixing()
            } else {
                WindowLayout {
                    pop_outs: Vec::new(),
                    frame: None,
                    display: None,
                    on_top: false,
                    tree: Node::Pane(0),
                }
            },
            layout: BarLayout::new(meters.len()),
            display: None,
            screens: Vec::new(),
            loose: Vec::new(),
            listen_to: ListenTo::SystemCapture,
            capture: Capture::Starting,
            send_plugins: Vec::new(),
            meters: meters
                .into_iter()
                .map(|settings| MeterSlot {
                    meter: Meter::new(settings),
                    pick: None,
                    show_source_label: false,
                    overrides: Vec::new(),
                    reference: None,
                    showing: None,
                    overlay: None,
                    overlay_showing: None,
                    listening_b: false,
                    ab_song: None,
                    ab_region: None,
                    ab_position: None,
                    activity: activity::Activity::default(),
                })
                .collect(),
            pointer: None,
            dragging: None,
            arranging: None,
            note_until: None,
            note: Note::OutputChanged,
            silent_since: None,
            quiet: false,
            visible: true,
            app: AppSettings::default(),
            refresh_rate: None,
            menu: None,
            settings_open: false,
            themes: themes::Themes::new(),
            curves: curves::Curves::default(),
            targets: targets::Targets::default(),
            ab_overviews: std::collections::HashMap::new(),
            uploads: Vec::new(),
            presets: Presets::default(),
            capture_rate: None,
            touched: false,
            save_after: None,
            changed: true,
            drawn: None,
            drawn_at: None,
            fresh: false,
            onboarding: Onboarding::default(),
            taps: phase_scope::Taps::default(),
            history: undo::History::default(),
        }
    }

    /// The same core as if it ran on `platform`, for what the screen button offers.
    pub fn on_platform(mut self, platform: Platform) -> AppCore {
        self.platform = platform;
        self
    }

    /// Theme files to write into the themes folder since the last call.
    pub fn take_writes(&mut self) -> Vec<FileWrite> {
        self.themes.take_writes()
    }

    /// Reference curve files to write into the curves folder since the last call.
    pub fn take_curve_writes(&mut self) -> Vec<FileWrite> {
        self.curves.take_writes()
    }

    /// Target files to write into the targets folder since the last call.
    pub fn take_target_writes(&mut self) -> Vec<FileWrite> {
        self.targets.take_writes()
    }

    fn main_screen(&self) -> Option<&Screen> {
        self.screens
            .iter()
            .find(|s| s.main)
            .or(self.screens.first())
    }

    fn main_display(&self) -> Option<Display> {
        self.main_screen().map(|s| s.display)
    }

    /// The screen a saved display means, if it's connected.
    fn found(&self, reference: Option<&DisplayRef>) -> Option<&Screen> {
        displays::find(reference?, &self.screens).map(|i| &self.screens[i])
    }

    /// Whether a window's saved display is missing (`None` means main: never missing).
    fn missing(&self, reference: Option<&DisplayRef>) -> bool {
        reference.is_some() && self.found(reference).is_none()
    }

    /// The display the Bar docks on: its own if connected, else the main one.
    fn bar_display(&self) -> Option<Display> {
        self.found(self.layout.display.as_ref())
            .map(|s| s.display)
            .or_else(|| self.main_display())
    }

    /// An on-screen frame as a window saves it: relative to the display it's
    /// on, and that display (`None` for the main one or an unidentified one).
    fn anchor(&self, frame: Rect) -> (Rect, Option<DisplayRef>) {
        let Some(i) = displays::screen_at(frame, &self.screens) else {
            return (frame, None);
        };
        let screen = &self.screens[i];
        let reference = self
            .main_screen()
            .filter(|main| !screen.main && !std::ptr::eq(*main, screen))
            .and_then(|main| DisplayRef::of(screen, main));
        (displays::relative(frame, &screen.display), reference)
    }

    /// The current layout's Pop-outs.
    fn pop_outs(&self) -> &[PopOut] {
        match self.mode {
            LayoutMode::Bar => &self.layout.pop_outs,
            LayoutMode::Window => &self.window.pop_outs,
        }
    }

    /// `meter`'s Pop-out in the current layout.
    fn pop_out_mut(&mut self, meter: usize) -> Option<&mut PopOut> {
        let pop_outs = match self.mode {
            LayoutMode::Bar => &mut self.layout.pop_outs,
            LayoutMode::Window => &mut self.window.pop_outs,
        };
        pop_outs.iter_mut().find(|p| p.meter == meter)
    }

    /// Where a Pop-out shows: on its display (`None` is the main one), or
    /// while it's missing at the same offset on `home`, the display its Bar
    /// or window is saved on.
    fn pop_out_on_screen(&self, pop_out: &PopOut, home: Option<&DisplayRef>) -> Rect {
        let display = self
            .found(pop_out.display.as_ref())
            .or_else(|| self.found(home.filter(|_| pop_out.display.is_some())))
            .map(|s| s.display)
            .or_else(|| self.main_display());
        match display {
            Some(display) => self.put(WindowKey::PopOut(pop_out.meter), pop_out.frame, &display),
            None => pop_out.frame,
        }
    }

    /// A window's saved `frame` on `display`: inside it, unless the user put
    /// the window there.
    fn put(&self, key: WindowKey, frame: Rect, display: &Display) -> Rect {
        if self.loose.contains(&key) {
            displays::absolute(frame, display)
        } else {
            displays::place(frame, display)
        }
    }

    /// The user moved or resized the window `key`.
    fn set_loose(&mut self, key: WindowKey) {
        if !self.loose.contains(&key) {
            self.loose.push(key);
        }
    }

    /// Where the Window shows: on its display, or the main one while it's missing.
    fn window_on_screen(&self) -> Option<Rect> {
        let frame = self.window.frame?;
        let display = self
            .found(self.window.display.as_ref())
            .map(|s| s.display)
            .or_else(|| self.main_display());
        Some(match display {
            Some(display) => self.put(WindowKey::Main, frame, &display),
            None => frame,
        })
    }

    /// The names of the saved displays the current layout misses.
    fn missing_displays(&self) -> Vec<String> {
        let mut refs: Vec<&DisplayRef> = Vec::new();
        refs.extend(match self.mode {
            LayoutMode::Bar => self.layout.display.as_ref(),
            LayoutMode::Window => self.window.display.as_ref(),
        });
        refs.extend(self.pop_outs().iter().filter_map(|p| p.display.as_ref()));
        let mut names: Vec<String> = Vec::new();
        for reference in refs {
            if self.found(Some(reference)).is_none() && !names.contains(&reference.name) {
                names.push(reference.name.clone());
            }
        }
        names
    }

    /// Keep here: windows away from their missing display adopt where they are.
    fn keep_here(&mut self) -> bool {
        let mut changed = false;
        if self.missing(self.layout.display.as_ref()) {
            self.layout.display = None;
            changed = true;
        }
        let reanchored = |pop_outs: &[PopOut], home: Option<&DisplayRef>| -> Vec<PopOut> {
            pop_outs
                .iter()
                .map(|p| {
                    if !self.missing(p.display.as_ref()) {
                        return p.clone();
                    }
                    let (frame, display) = self.anchor(self.pop_out_on_screen(p, home));
                    PopOut {
                        frame,
                        display,
                        ..p.clone()
                    }
                })
                .collect()
        };
        let bar = reanchored(&self.layout.pop_outs, self.layout.display.as_ref());
        let window = reanchored(&self.window.pop_outs, self.window.display.as_ref());
        changed |= bar != self.layout.pop_outs || window != self.window.pop_outs;
        self.layout.pop_outs = bar;
        self.window.pop_outs = window;
        if self.missing(self.window.display.as_ref()) {
            if let Some(on_screen) = self.window_on_screen() {
                let (frame, display) = self.anchor(on_screen);
                self.window.frame = Some(frame);
                self.window.display = display;
            } else {
                self.window.display = None;
            }
            changed = true;
        }
        changed
    }

    /// The display the Bar is on, once the shell has said.
    pub fn display(&self) -> Option<Display> {
        self.display
    }

    /// Whether any window can be seen.
    pub fn visible(&self) -> bool {
        self.visible
    }

    /// Whether the Meters have settled in silence: silence can't change the
    /// screen any more, so only an audible block needs to wake the app. A
    /// [`Decision::Sleep`] without a time alone doesn't mean this: between
    /// frames, silence still moves peaks and holds on.
    pub fn settled(&self) -> bool {
        self.quiet
    }

    pub fn mode(&self) -> LayoutMode {
        self.mode
    }

    pub fn window_layout(&self) -> &WindowLayout {
        &self.window
    }

    pub fn layout(&self) -> &BarLayout {
        &self.layout
    }

    /// Where a new Pop-out for `meter` goes: next to its place in the Bar, or
    /// just off its pane in Window mode, inside the display.
    fn pop_out_frame(&self, meter: usize) -> Rect {
        match self.mode {
            LayoutMode::Bar => self.pop_out_frame_by_bar(meter),
            LayoutMode::Window => self.pop_out_frame_by_pane(meter),
        }
    }

    fn pop_out_frame_by_pane(&self, meter: usize) -> Rect {
        // Far enough to see it's a window of its own.
        const OFFSET: f32 = 40.0;
        let (width, height) = layout::POP_OUT_SIZE;
        let window = self.window_on_screen();
        let (x, y) = window.map_or((100.0, 100.0), |window| {
            let (panes, _) = self.window.place(WHOLE);
            let pane = panes
                .iter()
                .find(|(m, _)| *m == meter)
                .map_or(WHOLE, |(_, frame)| *frame);
            (
                window.x + pane.x * window.width + OFFSET,
                window.y + pane.y * window.height + OFFSET,
            )
        });
        let frame = Rect {
            x,
            y,
            width,
            height,
        };
        let display = window
            .and_then(|window| displays::screen_at(window, &self.screens))
            .map(|i| self.screens[i].display)
            .or_else(|| self.main_display());
        display.map_or(frame, |display| frame.clamped_to(display.usable))
    }

    fn pop_out_frame_by_bar(&self, meter: usize) -> Rect {
        let (width, height) = layout::POP_OUT_SIZE;
        let Some(display) = self.bar_display() else {
            return Rect {
                x: 100.0,
                y: 100.0,
                width,
                height,
            };
        };
        let bar = self.layout.frame_on(&display);
        let start: f32 = self
            .layout
            .meters
            .iter()
            .take_while(|(m, _)| *m != meter)
            .map(|(_, share)| share)
            .sum();
        // Room for the Pop-out's title bar, which sits above its frame.
        let gap = 40.0;
        let frame = match self.layout.edge {
            Edge::Bottom => Rect {
                x: bar.x + start * bar.width,
                y: bar.y - height - gap,
                width,
                height,
            },
            Edge::Top => Rect {
                x: bar.x + start * bar.width,
                y: bar.bottom() + gap,
                width,
                height,
            },
            Edge::Left => Rect {
                x: bar.right() + gap,
                y: bar.y + start * bar.height,
                width,
                height,
            },
            Edge::Right => Rect {
                x: bar.x - width - gap,
                y: bar.y + start * bar.height,
                width,
                height,
            },
        };
        frame.clamped_to(display.usable)
    }

    /// The app settings, with the frame-rate cap kept within the display's refresh rate.
    pub fn app_settings(&self) -> AppSettings {
        self.app
    }

    /// Whether System Capture may run: only after Start listening, so the
    /// macOS permission prompt follows the welcome card's explanation.
    pub fn may_capture(&self) -> bool {
        Onboarding::may_capture(&self.presets.settings.first_launch)
    }

    /// Whether the shell should list Send Plugins while on System Capture
    /// (for the one-time "is sending" note).
    pub fn wants_send_plugins_listed(&self) -> bool {
        self.listen_to == ListenTo::SendPlugins
            || Onboarding::wants_send_plugins(&self.presets.settings.first_launch)
    }

    /// The virtual desktop tip to show as a tray notification, once.
    pub fn take_desktop_tip(&mut self) -> bool {
        self.onboarding.take_desktop_tip()
    }

    /// Show in Dock (macOS).
    pub fn show_in_dock(&self) -> bool {
        self.presets.settings.show_in_dock
    }

    pub fn launch_at_login(&self) -> bool {
        self.presets.settings.launch_at_login
    }

    /// When the update check last ran (seconds since the Unix epoch; 0 for never).
    pub fn last_update_check(&self) -> u64 {
        self.presets.settings.last_update_check
    }

    /// The shortest time between two new frames, as the app settings and
    /// the display's refresh rate say.
    pub fn frame_interval(&self) -> Duration {
        self.app.frame_interval(self.refresh_rate)
    }

    /// Whether the shell should present the last frame again on the coming
    /// refresh: matching the display while frames are coming, so the next
    /// new one lands on its refresh.
    pub fn keeps_presenting(&self, now: Duration) -> bool {
        let Some(within) = self.app.present_for(self.refresh_rate) else {
            return false;
        };
        self.visible
            && self
                .drawn_at
                .is_some_and(|at| now.saturating_sub(at) < within)
    }

    /// The highest frame-rate cap the settings offer: the display's refresh
    /// rate, and never below the default.
    pub fn max_frame_rate_cap(&self) -> u32 {
        self.refresh_rate
            .unwrap_or(settings::DEFAULT_FRAME_RATE_CAP)
            .max(settings::DEFAULT_FRAME_RATE_CAP)
    }

    fn clamp_frame_rate_cap(&mut self) {
        self.app.frame_rate_cap = self
            .app
            .frame_rate_cap
            .clamp(settings::MIN_FRAME_RATE_CAP, self.max_frame_rate_cap());
    }

    /// The settings of the Meter at `meter`, if there is one.
    pub fn meter_settings(&self, meter: usize) -> Option<MeterSettings> {
        self.meters.get(meter).map(|slot| slot.meter.settings())
    }

    pub fn listen_to(&self) -> ListenTo {
        self.listen_to
    }

    /// The Send Plugin a Meter picked, if it did.
    pub fn pick(&self, meter: usize) -> Option<&Pick> {
        self.meters.get(meter)?.pick.as_ref()
    }

    /// The Send Plugins to listen to: the ones the Meters show. The shell sets
    /// their listened-to flags and clears the others'. Empty on System Capture.
    pub fn listened(&self) -> Vec<u64> {
        let mut ids: Vec<u64> = self
            .meters
            .iter()
            .filter_map(|slot| slot.showing.map(|showing| showing.id))
            .chain(self.meters.iter().filter_map(|slot| slot.overlay_showing))
            .collect();
        ids.sort_unstable();
        ids.dedup();
        ids
    }

    pub fn handle(&mut self, event: Event, now: Duration) {
        use Event::*;
        let mut record = None;
        match event {
            Undo | Redo => {
                self.step(matches!(event, Redo), now);
                self.changed = true;
                return;
            }
            PresetFiles { files, settings } => {
                let open = self.presets.load(files, settings);
                self.onboarding.loaded(&self.presets.settings.first_launch);
                let stored = &self.presets.settings;
                self.app.frame_rate_cap = stored.frame_rate_cap;
                self.app.match_display = stored.match_display;
                self.app.check_for_updates = stored.check_for_updates;
                self.clamp_frame_rate_cap();
                if let Some(data) = open {
                    self.loose.clear();
                    self.apply(data, now);
                    self.presets.opened_as(self.current_data());
                    self.history.reset(self.snapshot());
                }
                self.changed = true;
                return;
            }
            SwitchPreset { .. }
            | PresetShortcut { .. }
            | RevertPreset
            | SavePresetAsNew
            | DuplicatePreset { .. }
            | RenamePreset { .. }
            | DeletePreset { .. }
            | MovePreset { .. }
            | ResetPreset { .. }
            | ImportPreset(_) => {
                self.handle_preset(event, now);
                self.changed = true;
                return;
            }
            // What doesn't change what a Preset saves.
            Audio(_)
            | SendPluginAudio { .. }
            | Pointer(_)
            | Release { .. }
            | SetArranging(_)
            | Visible(_)
            | CaptureStarted { .. }
            | CaptureFailed(_)
            | DisplayRefreshRate(_)
            | ListenB { .. }
            | AbRegion { .. }
            | AbOverview { .. }
            | AbPosition { .. }
            | BAudio { .. }
            | Display(_)
            | ThemeFiles(_)
            | CurveFiles(_)
            | ResetLongTerm { .. }
            | TargetFiles(_)
            | LearnSong { .. }
            | CancelLearning { .. }
            | RemoveTargetSong { .. }
            | FreezeTonalBalance { .. }
            | UploadProgress { .. }
            | CompareFile { .. }
            | CheckFile { .. }
            | SystemAppearance(_)
            | OpenMenu { .. }
            | CloseMenu
            | ShowSettings(_)
            | ShowNote(_)
            | UpdateChecked { .. }
            | StartListening
            | CloseWelcome
            | ShowWelcome
            | CloseCard
            | SetShowInDock(_)
            | SetLaunchAtLogin(_)
            | DesktopWithoutBar
            | ResetLoudness { .. } => {}
            // Auto-save a short pause after the last change (with a Preset open).
            _ if self.presets.current_index().is_some() => {
                self.save_after = Some(now + AUTOSAVE_DELAY);
                self.touched = true;
                record = Some(undo::kind(&event));
            }
            _ => {}
        }
        let theme_files = matches!(event, ThemeFiles(_));
        if let CaptureStarted { sample_rate } = event {
            self.capture_rate = Some(sample_rate);
        }
        if let SetApp(app) = event {
            let stored = &mut self.presets.settings;
            stored.frame_rate_cap = app.frame_rate_cap;
            stored.match_display = app.match_display;
            stored.check_for_updates = app.check_for_updates;
            self.presets.save_settings();
        }
        // Each move is a step of its own, however quickly they follow.
        if matches!(event, MoveMeter { .. }) {
            self.history.end_step();
        }
        self.handle_event(event, now);
        if let Some(kind) = record {
            let current = self.snapshot();
            self.history.changed(kind, current, now);
        } else if theme_files {
            // The folder's Themes as they are now, not a change to undo.
            let current = self.snapshot();
            self.history.settle(current);
        }
    }

    /// What Undo and Redo bring back: the Preset's state, its window left
    /// where it is, and the folder Themes it uses.
    fn snapshot(&self) -> undo::Snapshot {
        let mut data = self.current_data();
        data.window.frame = None;
        data.window.display = None;
        let mut themes: Vec<Theme> = Vec::new();
        for name in [&data.theme.light, &data.theme.dark] {
            if let Some((theme, false)) = self.themes.get(name)
                && !themes.iter().any(|t| t.name == theme.name)
            {
                themes.push(theme.clone());
            }
        }
        undo::Snapshot { data, themes }
    }

    /// Undo (or Redo, `forward`): back to the state before the last change.
    fn step(&mut self, forward: bool, now: Duration) {
        let current = self.snapshot();
        let state = if forward {
            self.history.redo(current)
        } else {
            self.history.undo(current)
        };
        let Some(state) = state else {
            return;
        };
        self.restore(state, now);
        if self.presets.current_index().is_some() {
            self.save_after = Some(now + AUTOSAVE_DELAY);
            self.touched = true;
        }
    }

    /// Puts a step's state back. Meters whose settings didn't change keep
    /// running as they are; only a different set of Meters starts over.
    fn restore(&mut self, state: undo::Snapshot, now: Duration) {
        for theme in &state.themes {
            self.themes.restore(theme);
        }
        let mut data = state.data.sanitised();
        data.window.frame = self.window.frame;
        data.window.display = self.window.display.clone();
        let same_meters = data.meters.len() == self.meters.len()
            && data
                .meters
                .iter()
                .zip(&self.meters)
                .all(|(m, slot)| m.settings.kind() == slot.meter.settings().kind());
        if !same_meters {
            self.apply(data, now);
            return;
        }
        let mut reroute = false;
        for (slot, m) in self.meters.iter_mut().zip(data.meters) {
            if slot.meter.settings() != m.settings {
                slot.meter.set_settings(m.settings.clamped());
            }
            reroute |= slot.pick != m.send_plugin || slot.overlay != m.overlay;
            slot.pick = m.send_plugin;
            slot.overlay = m.overlay;
            slot.show_source_label = m.show_source_label;
            slot.overrides = m.overrides.iter().map(|o| (o.role, o.colour)).collect();
            slot.reference = m.reference;
        }
        self.layout = data.bar;
        if self.layout.screen == ScreenMode::ReserveSpace && self.platform == Platform::MacOs {
            self.layout.screen = ScreenMode::FloatOnTop;
        }
        self.window = data.window;
        self.mode = data.mode;
        self.let_go();
        self.themes
            .choose_names(&data.theme.light, &data.theme.dark);
        if data.listen_to != self.listen_to {
            self.handle_event(Event::SetListenTo(data.listen_to), now);
        } else if reroute && self.listen_to == ListenTo::SendPlugins {
            self.route(now);
        }
        self.changed = true;
    }

    fn handle_preset(&mut self, event: Event, now: Duration) {
        // Whatever is pending goes into the current Preset first; not when it's
        // about to be undone, or on a built-in saved elsewhere anyway, where
        // it would leave a copy nobody asked for.
        let before = self.presets.current_index();
        let built_in = self.presets.current_built_in();
        let dropped = match event {
            Event::RevertPreset => true,
            Event::SavePresetAsNew => built_in,
            Event::ResetPreset { index } | Event::DeletePreset { index } => {
                built_in && Some(index) == before
            }
            _ => false,
        };
        if dropped {
            self.save_after = None;
            self.touched = false;
        } else {
            self.save_now();
        }
        let open = match event {
            Event::SwitchPreset { index } => self.presets.switch(index),
            Event::PresetShortcut { number } => self.presets.shortcut(number),
            Event::RevertPreset => self.presets.opened().cloned(),
            Event::SavePresetAsNew => {
                let data = self.current_data();
                self.presets.save_as_new(data)
            }
            Event::DuplicatePreset { index } => {
                self.presets.duplicate(index);
                None
            }
            Event::RenamePreset { index, name } => {
                // The one in use, even if it just became a copy.
                let index = match self.presets.current_index() {
                    Some(current) if Some(index) == before => current,
                    _ => index,
                };
                self.presets.rename(index, name);
                None
            }
            Event::DeletePreset { index } => self.presets.delete(index),
            Event::MovePreset { from, to } => {
                self.presets.reorder(from, to);
                None
            }
            Event::ResetPreset { index } => self.presets.reset(index),
            Event::ImportPreset(text) => self.import(text, now),
            _ => None,
        };
        if let Some(data) = open {
            // Saved as new, its windows are where they were.
            if !matches!(event, Event::SavePresetAsNew) {
                self.loose.clear();
            }
            self.apply(data, now);
            self.presets.opened_as(self.current_data());
            self.history.reset(self.snapshot());
            // Reverting saves the opened state back.
            if matches!(event, Event::RevertPreset) {
                self.touched = true;
                self.save_after = Some(now);
            }
        }
    }

    /// The current Preset as a `.dasmeter-preset` file: its name (for the
    /// file) and contents, with the custom Themes it uses.
    pub fn export(&self) -> Option<(String, String)> {
        let name = self.presets.current_name()?;
        let data = PresetData {
            name: name.clone(),
            ..self.current_data()
        };
        let mut themes: Vec<Theme> = Vec::new();
        for theme_name in [&data.theme.light, &data.theme.dark] {
            if let Some((theme, false)) = self.themes.get(theme_name)
                && !themes.iter().any(|t| t.name == theme.name)
            {
                themes.push(theme.clone());
            }
        }
        let mut curves: Vec<ReferenceCurve> = Vec::new();
        let mut targets: Vec<Target> = Vec::new();
        for slot in &self.meters {
            let Some(name) = slot.reference.as_deref() else {
                continue;
            };
            if slot.meter.is_tonal_balance() {
                if let Some(target) = self.targets.get(name)
                    && !targets.iter().any(|t| t.name == target.name)
                {
                    targets.push(target.clone());
                }
            } else if let Some(curve) = self.curves.get(name)
                && !curves.iter().any(|c| c.name == curve.name)
            {
                curves.push(curve.clone());
            }
        }
        let file = sharing::SharedPreset::new(data, themes)
            .with_curves(curves)
            .with_targets(targets);
        Some((name, file.to_toml()))
    }

    /// Imports a shared Preset: its Themes first (reused if identical,
    /// "(2)" if they differ, installed if new), then the Preset under a free
    /// name. Returns it to open; a bad file changes nothing.
    fn import(&mut self, text: &str, now: Duration) -> Option<PresetData> {
        let sharing::Imported {
            preset: mut data,
            themes,
            curves,
            targets,
        } = match sharing::SharedPreset::from_toml(text) {
            Ok(file) => file,
            Err(_) => {
                self.show_note(Note::ImportFailed, now);
                return None;
            }
        };
        for theme in themes {
            if let Some((existing, _)) = self.themes.get(&theme.name)
                && existing.palette == theme.palette
                && existing.styling == theme.styling
            {
                continue;
            }
            let original = theme.name.clone();
            let installed = self.themes.install(theme);
            for reference in [&mut data.theme.light, &mut data.theme.dark] {
                if *reference == original {
                    reference.clone_from(&installed);
                }
            }
        }
        for curve in curves {
            let original = curve.name.clone();
            let installed = self.curves.install(curve);
            for meter in &mut data.meters {
                if !matches!(meter.settings, MeterSettings::TonalBalance(_))
                    && meter.reference.as_deref() == Some(original.as_str())
                {
                    meter.reference = Some(installed.clone());
                }
            }
        }
        for target in targets {
            let original = target.name.clone();
            let installed = self.targets.install(target);
            for meter in &mut data.meters {
                if matches!(meter.settings, MeterSettings::TonalBalance(_))
                    && meter.reference.as_deref() == Some(original.as_str())
                {
                    meter.reference = Some(installed.clone());
                }
            }
        }
        self.presets.import(data)
    }

    /// A Spectrum's Reference curve for the scene: its name, and its levels at
    /// the Spectrum's points with the Spectrum's slope (empty while missing).
    fn reference_scene(&self, slot: &MeterSlot) -> Option<scene::ReferenceScene> {
        let name = slot.reference.clone()?;
        let MeterSettings::Spectrum(settings) = slot.meter.settings() else {
            return None;
        };
        let levels = match (self.curves.get(&name), slot.meter.spectrum_frequencies()) {
            (Some(curve), Some(frequencies)) => {
                dasmeter_analysis::reference_at(&curve.levels, frequencies, settings.analysis.slope)
                    .into_iter()
                    .map(|l| (l * 10.0).round() / 10.0)
                    .collect()
            }
            _ => Vec::new(),
        };
        let missing = self.curves.get(&name).is_none();
        Some(scene::ReferenceScene {
            name,
            levels,
            missing,
        })
    }

    /// A Tonal Balance Meter's Target, learning and Freeze for the scene.
    fn tonal_balance_scene(&self, meter: usize, slot: &MeterSlot) -> Option<TonalBalanceScene> {
        let MeterSettings::TonalBalance(settings) = slot.meter.settings() else {
            return None;
        };
        let target = slot.reference.clone().map(|name| {
            let target = self.targets.get(&name);
            TargetScene::new(name, target, &settings, slot.meter.settled_key())
        });
        let ab = target
            .as_ref()
            .and_then(|t| t.song_file.clone())
            .map(|(file, loudness)| AbScene {
                b: slot.listening_b,
                region: slot
                    .ab_region
                    .filter(|_| slot.ab_song.as_ref() == Some(&file)),
                overview: self.ab_overviews.get(&file).cloned(),
                position: slot.ab_position.filter(|_| slot.listening_b),
                file,
                gain_db: slot.meter.tonal_summary().map_or(0.0, |mix| {
                    let gain = (mix.loudness - loudness).clamp(
                        tonal_balance::AB_GAIN_RANGE.0,
                        tonal_balance::AB_GAIN_RANGE.1,
                    );
                    (gain * 10.0).round() / 10.0
                }),
            });
        Some(TonalBalanceScene {
            target,
            ab,
            learning: slot.meter.learning_seconds(),
            frozen: slot.meter.is_frozen(),
            comparing: slot.meter.comparing().map(str::to_owned),
            upload: self
                .uploads
                .iter()
                .find(|(m, _)| *m == meter)
                .map(|(_, u)| u.clone()),
        })
    }

    /// The audio file a Tonal Balance Meter's A/B plays, if its pick has one.
    fn ab_file(&self, meter: usize) -> Option<String> {
        let slot = self.meters.get(meter)?;
        let MeterSettings::TonalBalance(settings) = slot.meter.settings() else {
            return None;
        };
        let name = slot.reference.clone()?;
        TargetScene::new(
            name,
            self.targets.get(slot.reference.as_ref()?),
            &settings,
            None,
        )
        .song_file
        .map(|(file, _)| file)
    }

    /// A/B ends on a Meter whose pick no longer has a file to play, and a
    /// region is forgotten once another song is picked.
    fn end_unplayable_b(&mut self) {
        for meter in 0..self.meters.len() {
            let file = self.ab_file(meter);
            let slot = &mut self.meters[meter];
            if slot.listening_b && file.is_none() {
                slot.listening_b = false;
                slot.meter.set_listening_b(false);
            }
            if slot.ab_song.is_some() && slot.ab_song != file {
                slot.ab_song = None;
                slot.ab_region = None;
            }
            if !slot.listening_b {
                slot.ab_position = None;
            }
        }
    }

    fn show_note(&mut self, note: Note, now: Duration) {
        self.note = note;
        self.note_until = Some(now + NOTE_DURATION);
    }

    /// Saves a pending change now, as the app quits.
    pub fn save_pending(&mut self) {
        self.save_now();
    }

    /// Saves the current state into the current Preset if it changed.
    fn save_now(&mut self) {
        if self.save_after.take().is_some() || self.touched {
            let data = self.current_data();
            self.presets.save_current(data);
        }
        self.touched = false;
    }

    /// The app's state as a Preset holds it.
    pub fn current_data(&self) -> PresetData {
        let (light, dark) = self.themes.choice();
        PresetData {
            version: presets::PRESET_VERSION,
            name: String::new(),
            built_in: None,
            mode: self.mode,
            listen_to: self.listen_to,
            theme: ThemeRef { light, dark },
            bar: self.layout.clone(),
            window: self.window.clone(),
            meters: self
                .meters
                .iter()
                .map(|slot| MeterPreset {
                    settings: slot.meter.settings(),
                    send_plugin: slot.pick.clone(),
                    overlay: slot.overlay.clone(),
                    show_source_label: slot.show_source_label,
                    overrides: slot
                        .overrides
                        .iter()
                        .map(|&(role, colour)| RoleColour { role, colour })
                        .collect(),
                    reference: slot.reference.clone(),
                })
                .collect(),
        }
    }

    /// Whether the state differs from the current Preset as it was opened.
    fn changed_since_opened(&self) -> bool {
        let Some(opened) = self.presets.opened() else {
            return false;
        };
        let current = PresetData {
            name: opened.name.clone(),
            built_in: opened.built_in,
            ..self.current_data()
        };
        current != *opened
    }

    /// Puts a Preset's layout, Meters, Listen to and Theme into effect.
    fn apply(&mut self, data: PresetData, now: Duration) {
        let data = data.sanitised();
        self.meters = data
            .meters
            .iter()
            .map(|m| MeterSlot {
                meter: Meter::new(m.settings.clamped()),
                pick: m.send_plugin.clone(),
                show_source_label: m.show_source_label,
                overrides: m.overrides.iter().map(|o| (o.role, o.colour)).collect(),
                reference: m.reference.clone(),
                showing: None,
                overlay: m.overlay.clone(),
                overlay_showing: None,
                listening_b: false,
                ab_song: None,
                ab_region: None,
                ab_position: None,
                activity: activity::Activity::default(),
            })
            .collect();
        self.layout = data.bar;
        // A file from Windows can't reserve screen space on macOS.
        if self.layout.screen == ScreenMode::ReserveSpace && self.platform == Platform::MacOs {
            self.layout.screen = ScreenMode::FloatOnTop;
        }
        self.window = data.window;
        self.mode = data.mode;
        self.menu = None;
        self.let_go();
        self.dragging = None;
        self.themes
            .choose_names(&data.theme.light, &data.theme.dark);
        if data.listen_to != self.listen_to {
            self.listen_to = data.listen_to;
            self.capture = Capture::Starting;
        }
        match self.listen_to {
            ListenTo::SystemCapture => {
                if let (Capture::Live, Some(rate)) = (&self.capture, self.capture_rate) {
                    for slot in &mut self.meters {
                        slot.meter.start(rate);
                    }
                }
            }
            ListenTo::SendPlugins => self.route(now),
        }
        self.touched = false;
        self.save_after = None;
        self.changed = true;
    }

    /// The disk work Presets need since the last call.
    pub fn take_preset_ops(&mut self) -> Vec<PresetOp> {
        self.presets.take_ops()
    }

    fn handle_event(&mut self, event: Event, now: Duration) {
        match event {
            Event::CaptureStarted { sample_rate } => {
                let restarted = matches!(self.capture, Capture::Live);
                self.capture = Capture::Live;
                if self.listen_to != ListenTo::SystemCapture {
                    return;
                }
                if restarted {
                    self.show_note(Note::OutputChanged, now);
                }
                self.onboarding.capture_started(now);
                for slot in &mut self.meters {
                    slot.meter.start(sample_rate);
                }
            }
            Event::CaptureFailed(reason) => {
                self.capture = Capture::Failed(reason.to_owned());
                self.onboarding.capture_stopped();
                if self.listen_to != ListenTo::SystemCapture {
                    return;
                }
                for slot in &mut self.meters {
                    slot.meter.stop();
                }
            }
            Event::Audio(frames) => {
                if self.listen_to != ListenTo::SystemCapture {
                    return;
                }
                let audible = frames.iter().any(|&x| x != 0.0);
                let card_changed = self.onboarding.audio(audible, now);
                if !self.heard(audible, now) && !card_changed {
                    return;
                }
                let fed = self.fed_meters();
                for (i, slot) in self.meters.iter_mut().enumerate() {
                    if fed.contains(&i) {
                        slot.meter.process(frames);
                        slot.activity.hear(frames, now);
                    }
                }
            }
            Event::Visible(visible) => self.visible = visible,
            Event::Pointer(pointer) => {
                if pointer == self.pointer {
                    return;
                }
                self.pointer = pointer;
                for slot in &mut self.meters {
                    slot.meter.pointer_changed();
                }
                if let (Some((window, meter, start)), Some((over, at))) = (self.dragging, pointer)
                    && over == window
                    && let Some((to, _)) = self.plot_point(window, meter, at)
                {
                    self.meters[meter].meter.drag_box(start, to);
                }
            }
            Event::TapTempo { meter } => {
                let Some(slot) = self.meters.get_mut(meter) else {
                    return;
                };
                let MeterSettings::PhaseScope(mut settings) = slot.meter.settings() else {
                    return;
                };
                let Some(tempo) = self.taps.tap(meter, now) else {
                    return;
                };
                settings.tempo = tempo;
                slot.meter
                    .set_settings(MeterSettings::PhaseScope(settings).clamped());
            }
            Event::SetMeter { meter, settings } => match self.meters.get_mut(meter) {
                Some(slot) => slot.meter.set_settings(settings.clamped()),
                None => return,
            },
            Event::SetListenTo(listen_to) => {
                if listen_to == self.listen_to {
                    return;
                }
                self.listen_to = listen_to;
                // System Capture starts over when it comes back; Send Plugins
                // are routed from the last list until the next one arrives.
                self.capture = Capture::Starting;
                self.onboarding.capture_stopped();
                if listen_to == ListenTo::SendPlugins {
                    self.onboarding.close_found();
                }
                for slot in &mut self.meters {
                    slot.meter.stop();
                    slot.showing = None;
                }
                self.route(now);
            }
            Event::SendPlugins(listed) => {
                if self.listen_to == ListenTo::SystemCapture {
                    let flags = &mut self.presets.settings.first_launch;
                    if self.onboarding.send_plugins(listed, flags).0 {
                        self.presets.save_settings();
                    }
                }
                self.send_plugins = listed.to_vec();
                self.follow_renames();
                self.route(now);
            }
            Event::SendPluginAudio { id, frames, timing } => {
                let wanted = self.fed_meters();
                let mut fed = false;
                for (i, slot) in self.meters.iter_mut().enumerate() {
                    if !wanted.contains(&i) {
                        continue;
                    }
                    if slot.overlay_showing == Some(id) {
                        slot.meter.process_overlay(frames, timing);
                    }
                    if let Some(showing) = slot.showing.as_mut().filter(|s| s.id == id) {
                        slot.meter.process_timed(frames, timing);
                        slot.activity.hear(frames, now);
                        showing.fed_at = now;
                        fed = true;
                    }
                }
                if !fed {
                    return;
                }
            }
            Event::PickSendPlugin { meter, id } => {
                let Some(plugin) = self.send_plugins.iter().find(|p| p.id == id) else {
                    return;
                };
                if plugin.outdated || meter >= self.meters.len() {
                    return;
                }
                self.meters[meter].pick = Some(Pick::of(plugin));
                self.route(now);
            }
            Event::PickOverlay { meter, id } => {
                let Some(slot) = self.meters.get(meter) else {
                    return;
                };
                let pick = match id {
                    None => None,
                    Some(id) => {
                        let offered = self.overlay_choices(meter);
                        let Some(plugin) = offered.into_iter().find(|p| p.id == id) else {
                            return;
                        };
                        Some(Pick::of(plugin))
                    }
                };
                if slot.overlay == pick {
                    return;
                }
                self.meters[meter].overlay = pick;
                self.route(now);
            }
            Event::UseForAllMeters { meter } => {
                let Some(pick) = self.shown_pick(meter) else {
                    return;
                };
                for slot in &mut self.meters {
                    slot.pick = Some(pick.clone());
                }
                self.route(now);
            }
            Event::ShowSourceLabel { meter, shown } => match self.meters.get_mut(meter) {
                Some(slot) => slot.show_source_label = shown,
                None => return,
            },
            Event::Click { window, at } => {
                if self.menu.take().is_some() {
                    self.changed = true;
                    return;
                }
                if self.pick_up(window, at) {
                    return;
                }
                // A click closes a checked file, whatever the Source does.
                if let Some(meter) = self.meter_at(window, at)
                    && self.meters[meter].meter.file_view().is_some()
                {
                    self.handle(Event::CheckFile { meter, check: None }, now);
                    return;
                }
                if let Some((meter, id)) = self.item_at(window, at) {
                    self.handle(Event::PickSendPlugin { meter, id }, now);
                } else if self.listen_to == ListenTo::SystemCapture
                    && !self.may_capture()
                    && self.meter_at(window, at).is_some()
                {
                    // A Meter's Start listening button.
                    self.handle(Event::StartListening, now);
                } else if let Some(meter) = self.meter_at(window, at) {
                    if self.meters[meter].meter.zooms() {
                        self.press_on_spectrum(window, meter, at);
                    } else {
                        self.handle(Event::ResetLoudness { meter }, now);
                    }
                }
                return;
            }
            Event::Release { window, at } => {
                if self.drop_held(window, at, now) {
                    return;
                }
                let Some((from, meter, start)) = self.dragging.take() else {
                    return;
                };
                if from == window
                    && let Some((to, _)) = self.plot_point(window, meter, at)
                {
                    self.meters[meter].meter.drag_box(start, to);
                }
                self.meters[meter].meter.end_drag();
            }
            Event::OpenMenu { window, at } => {
                let Some(meter) = self.meter_at(window, at) else {
                    return;
                };
                self.menu = Some(MeterMenu { meter, window, at });
            }
            Event::Display(display) => {
                let screen = Screen {
                    display,
                    fingerprint: None,
                    name: String::new(),
                    main: true,
                };
                if self.screens == [screen.clone()] {
                    return;
                }
                self.screens = vec![screen];
                self.display = Some(display);
            }
            Event::SetEdge(edge) => {
                if edge == self.layout.edge && self.layout.moved.is_none() {
                    return;
                }
                self.layout.edge = edge;
                self.layout.moved = None;
            }
            Event::MoveBar { to } => {
                let Some(display) = self.bar_display() else {
                    return;
                };
                if to.iter().any(|v| !v.is_finite()) {
                    return;
                }
                // Dragged more than half-way onto another display, it's there.
                let dragged = Rect {
                    x: to[0],
                    y: to[1],
                    ..self.layout.frame_on(&display)
                };
                let there = displays::screen_at(dragged, &self.screens)
                    .map(|i| &self.screens[i])
                    .filter(|screen| screen.display.frame != display.frame)
                    .map(|screen| (screen.display, screen.main))
                    .map(|(display, main)| (display, main, self.anchor(dragged).1))
                    // A display the OS doesn't identify can't be saved.
                    .filter(|(_, main, reference)| *main || reference.is_some());
                if let Some((display, _, reference)) = there {
                    self.layout.display = reference;
                    self.layout.move_to(to, &display);
                } else if !self.layout.move_to(to, &display) {
                    return;
                }
            }
            Event::SetBarThickness(thickness) => {
                if thickness.is_nan() {
                    return;
                }
                let thickness = thickness.clamp(layout::MIN_THICKNESS, 4_000.0);
                // What the user sees is capped; storing more than that would
                // make the next drag jump.
                let shown = match self.bar_display() {
                    Some(display) => {
                        let mut capped = self.layout.clone();
                        capped.thickness = thickness;
                        capped.thickness_on(&display)
                    }
                    None => thickness,
                };
                if shown == self.layout.thickness {
                    return;
                }
                self.layout.thickness = shown;
            }
            Event::MoveBarEnd { end, at } => {
                let Some(display) = self.bar_display() else {
                    return;
                };
                if !self.layout.move_end(end, at, &display) {
                    return;
                }
            }
            Event::MoveDivider { divider, at } => {
                if !self.layout.move_divider(divider, at) {
                    return;
                }
            }
            Event::PopOut { meter } => {
                let (frame, display) = self.anchor(self.pop_out_frame(meter));
                let popped = match self.mode {
                    LayoutMode::Bar => self.layout.pop_out(meter, frame),
                    LayoutMode::Window => self.window.pop_out(meter, frame),
                };
                if !popped {
                    return;
                }
                self.loose.retain(|key| *key != WindowKey::PopOut(meter));
                // Out of a window that's on top, it would open hidden behind it.
                let on_top = self.mode == LayoutMode::Window && self.window.on_top;
                if let Some(pop_out) = self.pop_out_mut(meter) {
                    pop_out.display = display;
                    pop_out.on_top = on_top;
                }
                self.menu = None;
            }
            Event::DockBack { meter } => {
                let docked = match self.mode {
                    LayoutMode::Bar => self.layout.dock_back(meter),
                    LayoutMode::Window => self.window.dock_back(meter),
                };
                if !docked {
                    return;
                }
                if self
                    .menu
                    .is_some_and(|m| m.window == WindowKey::PopOut(meter))
                {
                    self.menu = None;
                }
            }
            Event::PopOutMoved { meter, frame } => {
                let (min_w, min_h) = layout::MIN_POP_OUT;
                let frame = Rect {
                    width: frame.width.max(min_w),
                    height: frame.height.max(min_h),
                    ..frame
                };
                self.set_loose(WindowKey::PopOut(meter));
                // Last touch wins: wherever the user puts it is its place now.
                let (frame, display) = self.anchor(frame);
                let Some(pop_out) = self.pop_out_mut(meter) else {
                    return;
                };
                if pop_out.frame == frame && pop_out.display == display {
                    return;
                }
                pop_out.frame = frame;
                pop_out.display = display;
            }
            Event::SetPopOutOnTop { meter, on_top } => match self.pop_out_mut(meter) {
                Some(pop_out) if pop_out.on_top != on_top => pop_out.on_top = on_top,
                _ => return,
            },
            Event::CycleScreenMode => {
                self.layout.screen = self.layout.screen.next(self.platform);
            }
            Event::SetMode(mode) => {
                if mode == self.mode {
                    return;
                }
                self.mode = mode;
                self.let_go();
                self.loose.clear();
                self.menu = None;
            }
            Event::SplitPane { meter, direction } => {
                if self.mode != LayoutMode::Window || !self.window.in_window(meter) {
                    return;
                }
                let new = self.spare_meter(meter);
                if !self.window.tree.split_pane(meter, direction, new) {
                    return;
                }
                self.menu = None;
            }
            Event::ClosePane { meter } => {
                if self.mode != LayoutMode::Window || !self.window.close_pane(meter) {
                    return;
                }
                self.menu = None;
            }
            Event::MoveSplit { split, at } => {
                let Some(divider) = self
                    .drawn_window(WindowKey::Main)
                    .and_then(|w| w.dividers.iter().find(|d| d.split == split).copied())
                else {
                    return;
                };
                let a = divider.area;
                let ratio = match divider.direction {
                    Direction::SideBySide => (at - a.x) / a.width,
                    Direction::Stacked => (at - a.y) / a.height,
                };
                if !self.window.tree.set_ratio(split, ratio) {
                    return;
                }
            }
            Event::AddMeter { meter, kind } => {
                if meter >= self.meters.len() {
                    return;
                }
                // On the side nearest where the menu was opened; to the
                // right otherwise.
                let side = self.menu_side(meter).unwrap_or(Side::Right);
                let added = match self.mode {
                    LayoutMode::Bar => {
                        if !self.layout.meters.iter().any(|(m, _)| *m == meter) {
                            return;
                        }
                        // Before it when opened in its first half along the Bar.
                        let along_x = matches!(self.layout.edge, Edge::Top | Edge::Bottom);
                        let before = self.menu_half(meter, along_x).unwrap_or(false);
                        let new = self.spare_meter(meter);
                        self.layout.add_beside(meter, new, before).then_some(new)
                    }
                    LayoutMode::Window => {
                        if !self.window.in_window(meter) {
                            return;
                        }
                        let new = self.spare_meter(meter);
                        let (direction, first) = match side {
                            Side::Left => (Direction::SideBySide, true),
                            Side::Right => (Direction::SideBySide, false),
                            Side::Above => (Direction::Stacked, true),
                            Side::Below => (Direction::Stacked, false),
                        };
                        self.window
                            .tree
                            .split_pane_beside(meter, direction, new, first)
                            .then_some(new)
                    }
                };
                let Some(new) = added else {
                    return;
                };
                if self.meters[new].meter.settings().kind() != kind {
                    self.meters[new]
                        .meter
                        .set_settings(MeterSettings::default_of(kind));
                }
                self.menu = None;
            }
            Event::RemoveFromBar { meter } => {
                if self.mode != LayoutMode::Bar || !self.layout.remove(meter) {
                    return;
                }
                self.menu = None;
            }
            Event::AssignMeter { meter, kind } => {
                let Some(slot) = self.meters.get_mut(meter) else {
                    return;
                };
                if slot.meter.settings().kind() == kind {
                    return;
                }
                slot.meter.set_settings(MeterSettings::default_of(kind));
            }
            Event::SetArranging(on) => {
                if !self.set_arranging(on) {
                    return;
                }
                self.menu = None;
            }
            Event::MoveMeter { meter, onto, place } => {
                if !self.move_meter(meter, onto, place) {
                    return;
                }
            }
            Event::ToggleOnTop => match self.mode {
                LayoutMode::Bar => self.layout.screen = self.layout.screen.next(self.platform),
                // Its Pop-outs go along, else they'd be hidden behind it.
                LayoutMode::Window => {
                    let on_top = !self.window.on_top;
                    self.window.on_top = on_top;
                    for pop_out in &mut self.window.pop_outs {
                        pop_out.on_top = on_top;
                    }
                }
            },
            Event::WindowMoved(frame) => {
                self.set_loose(WindowKey::Main);
                let (frame, display) = self.anchor(frame);
                if self.window.frame == Some(frame) && self.window.display == display {
                    return;
                }
                self.window.frame = Some(frame);
                self.window.display = display;
            }
            Event::ThemeFiles(files) => self.themes.load(files),
            Event::SystemAppearance(appearance) => {
                if !self.themes.set_appearance(appearance) {
                    return;
                }
            }
            Event::ChooseTheme { light, dark } => {
                if !self.themes.choose(light, dark) {
                    return;
                }
            }
            Event::DuplicateTheme { theme } => {
                if self.themes.duplicate(theme).is_none() {
                    return;
                }
            }
            Event::RenameTheme { theme, name } => {
                let Some((old, new)) = self.themes.rename(theme, name) else {
                    return;
                };
                self.presets.rename_theme(&old, &new);
            }
            Event::SetThemeColour {
                theme,
                role,
                colour,
            } => {
                if !self.themes.set_colour(theme, role, colour) {
                    return;
                }
            }
            Event::SetThemeStyling { theme, styling } => {
                if !self.themes.set_styling(theme, styling) {
                    return;
                }
            }
            Event::CurveFiles(files) => self.curves.load(files),
            Event::SaveReferenceCurve { meter, name } => {
                let Some(slot) = self.meters.get_mut(meter) else {
                    return;
                };
                let Some((seconds, levels)) = slot.meter.long_term_curve() else {
                    return;
                };
                let name = self
                    .curves
                    .save(curves::ReferenceCurve::new(name, seconds, levels));
                slot.reference = Some(name);
            }
            Event::ShowReferenceCurve { meter, name } => {
                let Some(slot) = self.meters.get_mut(meter) else {
                    return;
                };
                let name = name.map(str::to_owned);
                if slot.reference == name {
                    return;
                }
                slot.reference = name;
            }
            Event::ResetLongTerm { meter } => {
                if !self
                    .meters
                    .get_mut(meter)
                    .is_some_and(|s| s.meter.reset_long_term())
                {
                    return;
                }
            }
            Event::TargetFiles(files) => self.targets.load(files),
            Event::ChooseTarget { meter, name } => {
                let Some(slot) = self
                    .meters
                    .get_mut(meter)
                    .filter(|s| s.meter.is_tonal_balance())
                else {
                    return;
                };
                let name = name.map(str::to_owned);
                if slot.reference == name {
                    return;
                }
                slot.reference = name;
            }
            Event::LearnSong { meter } => {
                if !self.meters.get_mut(meter).is_some_and(|s| s.meter.learn()) {
                    return;
                }
            }
            Event::CancelLearning { meter } => {
                if !self
                    .meters
                    .get_mut(meter)
                    .is_some_and(|s| s.meter.cancel_learning())
                {
                    return;
                }
            }
            Event::AddLearnedSong {
                meter,
                target,
                song,
            } => {
                let Some(slot) = self.meters.get_mut(meter) else {
                    return;
                };
                let MeterSettings::TonalBalance(settings) = slot.meter.settings() else {
                    return;
                };
                let Some(summary) = slot.meter.take_learned() else {
                    return;
                };
                let target = match target.trim() {
                    "" => slot
                        .reference
                        .clone()
                        .unwrap_or_else(|| targets::SONGS.to_owned()),
                    name => name.to_owned(),
                };
                let count = self.targets.get(&target).map_or(0, |t| t.songs.len());
                let song = match song.trim() {
                    "" => format!("Song {}", count + 1),
                    name => name.to_owned(),
                };
                let song = TargetSong::new(&song, settings.parts, &summary);
                let target = self.targets.add_song(&target, song);
                // The song just taught is what the Meter compares with.
                let added = self.targets.get(&target).map_or(0, |t| t.songs.len() - 1);
                slot.meter
                    .set_settings(MeterSettings::TonalBalance(TonalBalanceMeterSettings {
                        pick: TargetPick::Song(added),
                        ..settings
                    }));
                slot.reference = Some(target);
            }
            Event::AddTargetSongs {
                meter,
                target,
                songs,
            } => {
                if songs.is_empty() {
                    return;
                }
                let mut name = target.to_owned();
                let before = self.targets.get(target).map_or(0, |t| t.songs.len());
                for song in songs {
                    name = self.targets.add_song(&name, song.clone());
                }
                // A file added again keeps its place in the list.
                let first = songs[0]
                    .file
                    .as_deref()
                    .and_then(|file| self.targets.song_from(&name, file))
                    .unwrap_or(before);
                if let Some(slot) = self
                    .meters
                    .get_mut(meter)
                    .filter(|s| s.meter.is_tonal_balance())
                {
                    // The first song added is what the Meter compares with.
                    if let MeterSettings::TonalBalance(settings) = slot.meter.settings() {
                        slot.meter.set_settings(MeterSettings::TonalBalance(
                            TonalBalanceMeterSettings {
                                pick: TargetPick::Song(first),
                                ..settings
                            },
                        ));
                    }
                    slot.reference = Some(name);
                }
            }
            Event::RemoveTargetSong { target, song } => {
                if !self.targets.remove_song(target, song) {
                    return;
                }
                // Meters on a later song of it keep that song.
                for slot in &mut self.meters {
                    if slot.reference.as_deref() != Some(target) {
                        continue;
                    }
                    if let MeterSettings::TonalBalance(settings) = slot.meter.settings()
                        && let TargetPick::Song(i) = settings.pick
                        && i > song
                    {
                        slot.meter.set_settings(MeterSettings::TonalBalance(
                            TonalBalanceMeterSettings {
                                pick: TargetPick::Song(i - 1),
                                ..settings
                            },
                        ));
                    }
                }
            }
            Event::UploadProgress { meter, progress } => {
                let before = self.uploads.clone();
                self.uploads.retain(|(m, _)| *m != meter);
                if let Some(progress) = progress {
                    self.uploads.push((meter, progress.clone()));
                }
                if self.uploads == before {
                    return;
                }
            }
            Event::CheckFile { meter, check } => {
                if !self
                    .meters
                    .get_mut(meter)
                    .is_some_and(|s| s.meter.check_file(check.cloned()))
                {
                    return;
                }
            }
            Event::CompareFile { meter, file } => {
                let compare = file.map(|(name, summary)| (name.to_owned(), summary.clone()));
                if !self
                    .meters
                    .get_mut(meter)
                    .is_some_and(|s| s.meter.set_compare(compare))
                {
                    return;
                }
            }
            Event::ListenB { meter, b } => {
                let playable = self.ab_file(meter).is_some();
                let Some(slot) = self.meters.get_mut(meter) else {
                    return;
                };
                let b = b && playable;
                if slot.listening_b == b {
                    return;
                }
                slot.listening_b = b;
                slot.meter.set_listening_b(b);
            }
            Event::AbRegion { meter, region } => {
                let Some(file) = self.ab_file(meter) else {
                    return;
                };
                let length = self.ab_overviews.get(&file).map(|o| o.seconds);
                let region = region.and_then(|(a, b)| {
                    let (start, end) = (a.min(b).max(0.0), a.max(b));
                    let end = length.map_or(end, |l| end.min(l));
                    (end - start >= tonal_balance::AB_MIN_REGION).then_some((start, end))
                });
                let slot = &mut self.meters[meter];
                if slot.ab_region == region && slot.ab_song.as_ref() == Some(&file) {
                    return;
                }
                slot.ab_song = Some(file);
                slot.ab_region = region;
            }
            Event::AbOverview { file, overview } => {
                if self
                    .ab_overviews
                    .get(file)
                    .is_some_and(|o| **o == *overview)
                {
                    return;
                }
                self.ab_overviews
                    .insert(file.to_owned(), std::sync::Arc::new(overview.clone()));
            }
            Event::BAudio {
                frames,
                sample_rate,
            } => {
                let mut shown = false;
                for slot in &mut self.meters {
                    if matches!(slot.meter.settings(), MeterSettings::Spectrum(s) if s.show_b) {
                        slot.meter.process_b(frames, sample_rate, now);
                        shown = true;
                    }
                }
                if !shown {
                    return;
                }
            }
            Event::AbPosition { meter, seconds } => {
                let Some(slot) = self.meters.get_mut(meter) else {
                    return;
                };
                let seconds = seconds.map(|s| (s * 100.0).round() / 100.0);
                if slot.ab_position == seconds {
                    return;
                }
                slot.ab_position = seconds;
            }
            Event::FreezeTonalBalance { meter } => {
                if !self
                    .meters
                    .get_mut(meter)
                    .is_some_and(|s| s.meter.toggle_freeze())
                {
                    return;
                }
            }
            Event::SetOverride {
                meter,
                role,
                colour,
            } => {
                let Some(slot) = self.meters.get_mut(meter) else {
                    return;
                };
                let before = slot.overrides.clone();
                slot.overrides.retain(|(r, _)| *r != role);
                if let Some(colour) = colour {
                    slot.overrides.push((role, colour));
                }
                if slot.overrides == before {
                    return;
                }
            }
            // Handled in `handle`.
            Event::PresetFiles { .. }
            | Event::SwitchPreset { .. }
            | Event::PresetShortcut { .. }
            | Event::RevertPreset
            | Event::SavePresetAsNew
            | Event::DuplicatePreset { .. }
            | Event::RenamePreset { .. }
            | Event::DeletePreset { .. }
            | Event::MovePreset { .. }
            | Event::ResetPreset { .. }
            | Event::ImportPreset(_)
            | Event::Undo
            | Event::Redo => return,
            Event::Screens(screens) => {
                if self.screens == screens {
                    return;
                }
                // Plugged in, unplugged or rearranged: every window goes where
                // it can be seen. (A Dock or taskbar that moved isn't that.)
                let same = |a: &Screen, b: &Screen| {
                    a.display.frame == b.display.frame
                        && a.fingerprint == b.fingerprint
                        && a.main == b.main
                };
                if self.screens.len() != screens.len()
                    || !screens
                        .iter()
                        .all(|s| self.screens.iter().any(|old| same(old, s)))
                {
                    self.loose.clear();
                }
                self.screens = screens.to_vec();
                self.display = self.main_display();
            }
            Event::ShowNote(note) => self.show_note(note, now),
            Event::StartListening => {
                let flags = &mut self.presets.settings.first_launch;
                if self.onboarding.start_listening(flags).0 {
                    self.presets.save_settings();
                }
                if self.listen_to != ListenTo::SystemCapture {
                    self.handle_event(Event::SetListenTo(ListenTo::SystemCapture), now);
                }
            }
            Event::CloseWelcome => {
                let flags = &mut self.presets.settings.first_launch;
                if self.onboarding.close_welcome(flags).0 {
                    self.presets.save_settings();
                }
            }
            Event::ShowWelcome => self.onboarding.show_welcome(),
            Event::CloseCard => {
                self.onboarding.close_hint();
                self.onboarding.close_found();
            }
            Event::SetShowInDock(shown) => {
                self.presets.settings.show_in_dock = shown;
                self.presets.save_settings();
            }
            Event::SetLaunchAtLogin(on) => {
                self.presets.settings.launch_at_login = on;
                self.presets.save_settings();
            }
            Event::DesktopWithoutBar => {
                let flags = &mut self.presets.settings.first_launch;
                if self.onboarding.desktop_without_bar(flags).0 {
                    self.presets.save_settings();
                }
            }
            Event::UpdateChecked { at } => {
                self.presets.settings.last_update_check = at;
                self.presets.save_settings();
            }
            Event::KeepHere => {
                if !self.keep_here() {
                    return;
                }
            }
            Event::ShowOverFullscreen(shown) => {
                if shown == self.layout.show_over_fullscreen {
                    return;
                }
                self.layout.show_over_fullscreen = shown;
            }
            Event::CloseMenu => {
                if self.menu.take().is_none() {
                    return;
                }
            }
            Event::ShowSettings(open) => {
                if open == self.settings_open {
                    return;
                }
                self.settings_open = open;
                if open {
                    self.menu = None;
                }
            }
            Event::ResetLoudness { meter } => {
                if !self.meters.get_mut(meter).is_some_and(|s| s.meter.reset()) {
                    return;
                }
            }
            Event::SetApp(app) => {
                self.app = app;
                self.clamp_frame_rate_cap();
            }
            Event::DisplayRefreshRate(rate) => {
                if self.refresh_rate == Some(rate) {
                    return;
                }
                self.refresh_rate = Some(rate);
                self.clamp_frame_rate_cap();
            }
        }
        self.end_unplayable_b();
        self.changed = true;
    }

    /// The pick a Meter shows: its own, or the one it follows, or the only
    /// Send Plugin there is.
    fn shown_pick(&self, meter: usize) -> Option<Pick> {
        match self.resolve(meter) {
            Resolved::Plugin(plugin) => Some(Pick::of(plugin)),
            _ => self.meters.get(meter)?.pick.clone(),
        }
    }

    fn resolve(&self, meter: usize) -> Resolved<'_> {
        let own = self.meters[meter].pick.as_ref();
        let followed = self
            .meters
            .iter()
            .enumerate()
            .find_map(|(i, slot)| slot.pick.as_ref().filter(|_| i != meter));
        sources::resolve(own, followed, &self.send_plugins)
    }

    /// Picks follow their Send Plugin: a rename updates the stored name, and a
    /// pick found only by name (a new ID) takes the new ID.
    fn follow_renames(&mut self) {
        for slot in &mut self.meters {
            for pick in [&mut slot.pick, &mut slot.overlay].into_iter().flatten() {
                if let Some(plugin) = sources::find(pick, &self.send_plugins) {
                    *pick = Pick::of(plugin);
                }
            }
        }
    }

    /// Points each Meter's analyser at the Send Plugin it should show, and
    /// feeds idle Send Plugins' Meters silence. Does nothing on System Capture.
    fn route(&mut self, now: Duration) {
        if self.listen_to != ListenTo::SendPlugins {
            return;
        }
        // With exactly one Send Plugin and no picks, every Meter takes it, and
        // keeps it when more appear.
        if self.meters.iter().all(|slot| slot.pick.is_none()) {
            let mut usable = self.send_plugins.iter().filter(|p| p.usable());
            if let (Some(only), None) = (usable.next(), usable.next()) {
                let pick = Pick::of(only);
                for slot in &mut self.meters {
                    slot.pick = Some(pick.clone());
                }
            }
        }
        for meter in 0..self.meters.len() {
            let target = match self.resolve(meter) {
                Resolved::Plugin(plugin) => {
                    Some((plugin.id, plugin.sample_rate, plugin.mono, plugin.state))
                }
                _ => None,
            };
            let slot = &mut self.meters[meter];
            let Some((id, sample_rate, mono, state)) = target else {
                if slot.showing.take().is_some() {
                    slot.meter.stop();
                }
                slot.overlay_showing = None;
                continue;
            };
            match slot.showing {
                Some(showing) if showing.id == id && showing.sample_rate == sample_rate => {}
                previous => {
                    // Same Send Plugin at a new rate: reset like an output change.
                    if previous.is_some_and(|p| p.id == id) {
                        self.note = Note::OutputChanged;
                        self.note_until = Some(now + NOTE_DURATION);
                    }
                    slot.meter.start(sample_rate);
                    slot.overlay_showing = None; // a fresh analyser
                    slot.showing = Some(Showing {
                        id,
                        sample_rate,
                        fed_at: now,
                    });
                }
            }
            slot.meter.set_mono(mono);
            if state == SendPluginState::Idle {
                // An idle Send Plugin sends nothing: its Meters fall silent as
                // they would on quiet audio.
                if let Some(showing) = &mut slot.showing {
                    let seconds = now
                        .saturating_sub(showing.fed_at)
                        .as_secs_f64()
                        .min(MAX_IDLE_FEED_SECONDS);
                    let frames = (seconds * f64::from(sample_rate)) as usize;
                    feed_silence(&mut slot.meter, frames);
                    showing.fed_at = now;
                }
            }
        }
        // Phase Scopes and Spectrums take their Overlay Source while it's there.
        for meter in 0..self.meters.len() {
            let target = self.overlay_plugin(meter).map(|p| p.id);
            let slot = &mut self.meters[meter];
            if slot.showing.is_none() || slot.overlay_showing == target {
                continue;
            }
            slot.meter.set_overlay(target.is_some());
            slot.overlay_showing = target;
        }
    }

    /// The Send Plugins a Phase Scope or Spectrum may take as its Overlay Source: usable
    /// ones from the same DAW as the one it shows, but not that one. None on
    /// System Capture or for other Meters.
    fn overlay_choices(&self, meter: usize) -> Vec<&SendPlugin> {
        let Some(main) = self.overlay_main(meter) else {
            return Vec::new();
        };
        self.send_plugins
            .iter()
            .filter(|p| p.usable() && p.host_pid == main.host_pid && p.id != main.id)
            .collect()
    }

    /// The Overlay Source a Phase Scope takes now: its pick, if it's there
    /// and still in the same DAW as the Send Plugin the Meter shows.
    fn overlay_plugin(&self, meter: usize) -> Option<&SendPlugin> {
        let pick = self.meters[meter].overlay.as_ref()?;
        let main = self.overlay_main(meter)?;
        sources::find(pick, &self.send_plugins)
            .filter(|p| p.usable() && p.host_pid == main.host_pid && p.id != main.id)
    }

    /// The Send Plugin a Meter shows, if it's a Phase Scope or a Spectrum on
    /// Send Plugins and so can take an Overlay Source.
    fn overlay_main(&self, meter: usize) -> Option<&SendPlugin> {
        if self.listen_to != ListenTo::SendPlugins || !self.meters[meter].meter.takes_overlay() {
            return None;
        }
        match self.resolve(meter) {
            Resolved::Plugin(main) => Some(main),
            _ => None,
        }
    }

    /// The Meters the current layout shows.
    fn shown_meters(&self) -> Vec<usize> {
        match self.mode {
            LayoutMode::Bar => self
                .layout
                .meters
                .iter()
                .map(|(m, _)| *m)
                .chain(self.layout.pop_outs.iter().map(|p| p.meter))
                .collect(),
            LayoutMode::Window => self.window.tree.meters(),
        }
    }

    /// Notes silence and sound. Returns false for a silent block once the
    /// Meters have settled: it would change nothing, so it's skipped, and the
    /// app stays asleep until something audible comes.
    fn heard(&mut self, audible: bool, now: Duration) -> bool {
        if audible {
            self.silent_since = None;
            self.quiet = false;
            return true;
        }
        self.silent_since.get_or_insert(now);
        !(self.quiet && self.visible)
    }

    /// The longest peak hold of any Meter: how long silence must last before
    /// nothing more can change. (An infinite hold never changes on its own.)
    fn longest_hold(&self) -> Duration {
        self.meters
            .iter()
            .filter_map(|slot| match slot.meter.settings() {
                MeterSettings::Loudness(s) => Some(s.analysis.peak_hold),
                MeterSettings::Spectrum(s) => Some(s.analysis.peak_hold),
                _ => None,
            })
            .filter_map(|hold| match hold {
                dasmeter_analysis::PeakHold::For(time) => Some(time),
                dasmeter_analysis::PeakHold::Infinite => None,
            })
            .max()
            .unwrap_or_default()
    }

    /// The Meters audio goes to: the ones the layout shows, and while nothing
    /// can be seen only the Loudness Meters among them, whose integrated LUFS
    /// and peak hold must keep counting.
    fn fed_meters(&self) -> Vec<usize> {
        let mut shown = self.shown_meters();
        if !self.visible {
            shown
                .retain(|&i| matches!(self.meters[i].meter.settings(), MeterSettings::Loudness(_)));
        }
        shown
    }

    /// A Meter for a new pane: one no layout shows, else a new one. Either
    /// way it becomes a copy of `like` (settings, pick, Source label) and
    /// starts at its rate.
    fn spare_meter(&mut self, like: usize) -> usize {
        let used: Vec<usize> = self
            .window
            .tree
            .meters()
            .into_iter()
            .chain(self.layout.meters.iter().map(|(m, _)| *m))
            .chain(self.layout.pop_outs.iter().map(|p| p.meter))
            .collect();
        let settings = self.meters[like].meter.settings();
        let slot = MeterSlot {
            meter: Meter::new(settings),
            pick: self.meters[like].pick.clone(),
            show_source_label: self.meters[like].show_source_label,
            overrides: self.meters[like].overrides.clone(),
            reference: self.meters[like].reference.clone(),
            showing: None,
            overlay: self.meters[like].overlay.clone(),
            overlay_showing: None,
            listening_b: false,
            ab_song: None,
            ab_region: None,
            ab_position: None,
            activity: activity::Activity::default(),
        };
        let index = match (0..self.meters.len()).find(|i| !used.contains(i)) {
            Some(i) => {
                self.meters[i] = slot;
                // A Pop-out that came after the old one didn't after this one.
                for pop_out in &mut self.layout.pop_outs {
                    if let Some(after) = &mut pop_out.after {
                        after.retain(|&m| m != i);
                    }
                }
                i
            }
            None => {
                self.meters.push(slot);
                self.meters.len() - 1
            }
        };
        match self.listen_to {
            ListenTo::SystemCapture => {
                if let Some(rate) = self.meters[like].meter.sample_rate() {
                    self.meters[index].meter.start(rate);
                }
            }
            ListenTo::SendPlugins => {
                let now = self.drawn_at.unwrap_or_default();
                self.route(now);
            }
        }
        index
    }

    fn drawn_window(&self, key: WindowKey) -> Option<&WindowScene> {
        self.drawn.as_ref()?.windows.iter().find(|w| w.key == key)
    }

    /// The pickable item in a "Pick a Send Plugin" list on screen at `point`.
    fn item_at(&self, window: WindowKey, point: [f32; 2]) -> Option<(usize, u64)> {
        self.drawn_window(window)?
            .meters
            .iter()
            .find_map(|scene| match &scene.state {
                MeterState::PickSendPlugin(items) => items
                    .iter()
                    .find(|item| item.pickable && item.frame.locate(point).is_some())
                    .map(|item| (scene.meter, item.id)),
                _ => None,
            })
    }

    /// The Meter at `point` (window fractions) in the last scene drawn.
    /// Where `at` (window fractions) falls on a Meter's plot, as fractions
    /// of the plot (outside it below 0 or above 1), and the plot's size in
    /// logical px once the window's size is known.
    fn plot_point(
        &self,
        window: WindowKey,
        meter: usize,
        at: [f32; 2],
    ) -> Option<([f32; 2], Option<[f32; 2]>)> {
        let scene = self.drawn_window(window)?;
        let frame = scene.meters.iter().find(|m| m.meter == meter)?.frame;
        let local = [
            (at[0] - frame.x) / frame.width,
            (at[1] - frame.y) / frame.height,
        ];
        let inset = meters::METER_INSET;
        Some(
            match scene
                .frame
                .map(|r| [r.width * frame.width, r.height * frame.height])
            {
                Some([w, h]) if w > 4.0 * inset && h > 4.0 * inset => {
                    let (w, h) = (w - 2.0 * inset, h - 2.0 * inset);
                    (
                        [
                            (local[0] * (w + 2.0 * inset) - inset) / w,
                            (local[1] * (h + 2.0 * inset) - inset) / h,
                        ],
                        Some([w, h]),
                    )
                }
                _ => (local, None),
            },
        )
    }

    /// The left button went down on a Spectrum: closes its zoom window on
    /// the close button, does nothing elsewhere in it, and otherwise starts
    /// a box to zoom into.
    fn press_on_spectrum(&mut self, window: WindowKey, meter: usize, at: [f32; 2]) {
        let Some((point, size)) = self.plot_point(window, meter, at) else {
            return;
        };
        let slot = &mut self.meters[meter].meter;
        if let Some([left, top, right, bottom]) = slot.zoom_panel() {
            let inside = (left..=right).contains(&point[0]) && (top..=bottom).contains(&point[1]);
            if inside {
                // The close button: the title bar's square at the right.
                let [button_w, button_h] = size.map_or([0.05, 0.08], |[w, h]| {
                    [meters::ZOOM_TITLE_HEIGHT / w, meters::ZOOM_TITLE_HEIGHT / h]
                });
                if point[0] >= right - button_w && point[1] <= top + button_h {
                    slot.close_zoom();
                    self.changed = true;
                }
                return;
            }
        }
        self.dragging = Some((window, meter, point));
        slot.drag_box(point, point);
        self.changed = true;
    }

    /// Where in `meter` its open menu was opened, as fractions of the Meter.
    fn menu_point(&self, meter: usize) -> Option<[f32; 2]> {
        let menu = self.menu.filter(|m| m.meter == meter)?;
        self.drawn_window(menu.window)?
            .meters
            .iter()
            .find(|m| m.meter == meter)?
            .frame
            .locate(menu.at)
    }

    /// The edge of `meter` nearest where its menu was opened.
    fn menu_side(&self, meter: usize) -> Option<Side> {
        self.menu_point(meter).map(Side::nearest)
    }

    /// Whether the menu was opened in the first half of `meter` along x
    /// (`along_x`) or y.
    fn menu_half(&self, meter: usize, along_x: bool) -> Option<bool> {
        let [u, v] = self.menu_point(meter)?;
        Some(if along_x { u < 0.5 } else { v < 0.5 })
    }

    /// The Meter drawn at `point` (fractions of the window), if any.
    pub fn meter_at(&self, window: WindowKey, point: [f32; 2]) -> Option<usize> {
        self.drawn_window(window)?
            .meters
            .iter()
            .find(|meter| meter.frame.locate(point).is_some())
            .map(|meter| meter.meter)
    }

    /// Decides whether to draw now. On [`Decision::Draw`], the shell draws
    /// [`AppCore::scene`]; the core counts that as drawn at `now`.
    pub fn decide(&mut self, now: Duration) -> Decision {
        if self.save_after.is_some_and(|at| now >= at) {
            self.save_now();
            // Revert's offer follows the saved state.
            self.changed = true;
        }
        if !self.visible {
            return Decision::Sleep {
                until: self.save_after,
            };
        }
        let note_until = self.note_until.filter(|&until| until > now);
        let note_expired = self.note_until.is_some() && note_until.is_none();
        if !self.changed && !note_expired && self.drawn.is_some() {
            return Decision::Sleep {
                until: earliest(note_until, self.save_after),
            };
        }
        // Wait for the next frame before building a scene at all.
        if let Some(drawn_at) = self.drawn_at {
            let next_frame = drawn_at + self.frame_interval();
            if now < next_frame {
                return Decision::Sleep {
                    until: Some(next_frame),
                };
            }
        }
        if note_expired {
            self.note_until = None;
        }
        self.changed = false;
        let scene = self.build_scene(note_until.is_some(), now);
        if self.drawn.as_ref() == Some(&scene) {
            // Nothing visible changes any more, and the silence has outlasted
            // every peak hold: the Meters have settled.
            self.quiet = self.silent_since.is_some_and(|since| {
                now.saturating_sub(since) >= self.longest_hold() + SETTLE_MARGIN
            });
            return Decision::Sleep {
                until: earliest(note_until, self.save_after),
            };
        }
        self.drawn = Some(scene);
        self.drawn_at = Some(now);
        self.fresh = true;
        Decision::Draw
    }

    /// The scene to draw: the one from the last [`Decision::Draw`], or `None`
    /// before the first.
    pub fn scene(&self) -> Option<&Scene> {
        self.drawn.as_ref()
    }

    /// Moves the scrolling Meters' cameras in the scene to `now`: called as
    /// a frame is about to be drawn (once it's ready, just after a refresh),
    /// so each frame shows where they are when it's shown, however long it
    /// waited for the display.
    ///
    /// A new scene's frame also sets when the next one is due: counted from
    /// the refresh it lands on rather than from when it was built, so a late
    /// wake-up doesn't push every frame after it late too.
    pub fn retime(&mut self, now: Duration) {
        if std::mem::take(&mut self.fresh) {
            self.drawn_at = Some(now);
        }
        let (Some(scene), refresh) = (self.drawn.as_mut(), self.refresh_rate) else {
            return;
        };
        for meter in scene.windows.iter_mut().flat_map(|w| &mut w.meters) {
            if let MeterState::Live(
                MeterView::Waveform { completed, lag, .. }
                | MeterView::Spectrogram { completed, lag, .. },
            ) = &mut meter.state
                && let Some(slot) = self.meters.get_mut(meter.meter)
                && let Some(new) = slot.meter.scroll_lag(*completed, now, refresh)
            {
                *lag = new;
            }
        }
    }

    /// Bar mode's windows: the Bar and its Pop-outs, and where each Meter goes.
    fn bar_windows(&self) -> (Vec<(WindowKey, usize, Frame)>, Vec<WindowScene>) {
        let bar = &self.layout;
        let mut placed: Vec<(WindowKey, usize, Frame)> = Vec::new();
        let mut start = 0.0;
        for &(meter, share) in &bar.meters {
            let frame = if bar.edge.horizontal() {
                Frame {
                    x: start,
                    y: 0.0,
                    width: share,
                    height: 1.0,
                }
            } else {
                Frame {
                    x: 0.0,
                    y: start,
                    width: 1.0,
                    height: share,
                }
            };
            start += share;
            placed.push((WindowKey::Bar, meter, frame));
        }
        for pop_out in &bar.pop_outs {
            placed.push((WindowKey::PopOut(pop_out.meter), pop_out.meter, WHOLE));
        }
        let mut windows = vec![WindowScene {
            key: WindowKey::Bar,
            title: "Das-Meter".to_owned(),
            frame: self.bar_display().map(|display| bar.frame_on(&display)),
            on_top: bar.screen != ScreenMode::NormalWindow,
            // Moved off its edge, it no longer takes screen space.
            reserve_space: bar.screen == ScreenMode::ReserveSpace && bar.moved.is_none(),
            over_fullscreen: bar.show_over_fullscreen,
            screen: Some(bar.screen),
            edge: Some(bar.edge),
            meters: Vec::new(),
            dividers: Vec::new(),
            arrange: self.arrange_scene(WindowKey::Bar),
        }];
        windows.extend(self.pop_out_windows(&bar.pop_outs, bar.display.as_ref()));
        (placed, windows)
    }

    /// The windows of a layout's Pop-outs; `home` is the display that layout is on.
    fn pop_out_windows(&self, pop_outs: &[PopOut], home: Option<&DisplayRef>) -> Vec<WindowScene> {
        pop_outs
            .iter()
            .map(|pop_out| WindowScene {
                key: WindowKey::PopOut(pop_out.meter),
                title: format!(
                    "Das-Meter · {}",
                    self.meters[pop_out.meter].meter.kind_name()
                ),
                frame: Some(self.pop_out_on_screen(pop_out, home)),
                on_top: pop_out.on_top,
                reserve_space: false,
                over_fullscreen: false,
                screen: None,
                edge: None,
                meters: Vec::new(),
                dividers: Vec::new(),
                arrange: None,
            })
            .collect()
    }

    /// Window mode's window with its panes and dividers, and its Pop-outs.
    fn pane_windows(&self) -> (Vec<(WindowKey, usize, Frame)>, Vec<WindowScene>) {
        let (panes, dividers) = self.window.place(WHOLE);
        let pop_outs = &self.window.pop_outs;
        let placed = panes
            .into_iter()
            .map(|(meter, frame)| (WindowKey::Main, meter, frame))
            .chain(
                pop_outs
                    .iter()
                    .map(|p| (WindowKey::PopOut(p.meter), p.meter, WHOLE)),
            )
            .collect();
        let window = WindowScene {
            key: WindowKey::Main,
            title: "Das-Meter".to_owned(),
            frame: self.window_on_screen(),
            on_top: self.window.on_top,
            reserve_space: false,
            over_fullscreen: false,
            screen: None,
            edge: None,
            meters: Vec::new(),
            dividers,
            arrange: self.arrange_scene(WindowKey::Main),
        };
        let mut windows = vec![window];
        windows.extend(self.pop_out_windows(pop_outs, self.window.display.as_ref()));
        (placed, windows)
    }

    fn build_scene(&mut self, note: bool, now: Duration) -> Scene {
        let (placed, mut windows) = match self.mode {
            LayoutMode::Bar => self.bar_windows(),
            LayoutMode::Window => self.pane_windows(),
        };
        for (key, i, frame) in placed {
            // While arranging, the pointer moves Meters: they don't read it out.
            let pointer = self
                .pointer
                .filter(|(w, _)| *w == key && self.arrange_scene(key).is_none())
                .map(|(_, p)| p);
            let hovered = pointer.and_then(|p| frame.locate(p)).is_some();
            let (state, source) = match self.listen_to {
                ListenTo::SystemCapture => {
                    let state = match &self.capture {
                        Capture::Starting if !self.may_capture() => MeterState::NotListening,
                        Capture::Starting => MeterState::Starting,
                        Capture::Failed(reason) => MeterState::Unavailable(reason.clone()),
                        Capture::Live => self.live_state(i, frame, pointer, now),
                    };
                    let source = SourceLabel {
                        name: "System Capture".to_owned(),
                        colour: None,
                    };
                    (state, Some(source))
                }
                ListenTo::SendPlugins => match self.resolve(i) {
                    Resolved::Plugin(plugin) => {
                        let (name, rgb) = (plugin.name.clone(), plugin.colour);
                        let overlay = self.meters[i].overlay.as_ref().map(|pick| {
                            match self.overlay_plugin(i) {
                                Some(p) => (Some(colour(p.colour)), None),
                                None => (None, Some(pick.name.clone())),
                            }
                        });
                        let mut state = self.live_state(i, frame, pointer, now);
                        // A Spectrum's Overlay Source: its name and colour, or waiting for it.
                        if let MeterState::Live(MeterView::Spectrum { overlay: shown, .. }) =
                            &mut state
                        {
                            match (&overlay, self.overlay_plugin(i)) {
                                (Some(_), Some(p)) => {
                                    if let Some(shown) = shown {
                                        shown.name.clone_from(&p.name);
                                        shown.colour = Some(colour(p.colour));
                                    }
                                }
                                (Some((_, Some(waiting))), None) => {
                                    *shown = Some(Box::new(meters::SpectrumOverlay {
                                        levels: Vec::new(),
                                        collisions: Vec::new(),
                                        name: waiting.clone(),
                                        colour: None,
                                        waiting: true,
                                    }));
                                }
                                _ => {}
                            }
                        }
                        if let MeterState::Live(MeterView::PhaseScope { scope, .. }) = &mut state {
                            scope.colour = Some(colour(rgb));
                            let suggestions = matches!(
                                self.meters[i].meter.settings(),
                                MeterSettings::PhaseScope(s) if s.suggestions
                            );
                            match overlay {
                                Some((colour, None)) => {
                                    if let Some(shown) = &mut scope.overlay {
                                        shown.colour = colour;
                                        if suggestions {
                                            let other = self
                                                .overlay_plugin(i)
                                                .map_or_else(String::new, |p| p.name.clone());
                                            shown.advice = shown
                                                .fits
                                                .iter()
                                                .map(|fit| phase_scope::advice(fit, &name, &other))
                                                .collect();
                                        }
                                    }
                                }
                                Some((_, waiting)) => {
                                    scope.overlay = Some(ScopeOverlay {
                                        waiting,
                                        ..ScopeOverlay::default()
                                    });
                                }
                                None => {}
                            }
                            if !scope.said_tempo && scope.note.is_none() {
                                scope.note = Some(format!(
                                    "No tempo from {name}: {:.1} BPM typed in",
                                    scope.tempo
                                ));
                            }
                        }
                        let source = SourceLabel {
                            name,
                            colour: Some(colour(rgb)),
                        };
                        (state, Some(source))
                    }
                    Resolved::Waiting(name) => {
                        let source = SourceLabel {
                            name: name.clone(),
                            colour: None,
                        };
                        (MeterState::WaitingFor(name), Some(source))
                    }
                    Resolved::Choose => (MeterState::PickSendPlugin(self.items(frame)), None),
                    Resolved::Nothing => (MeterState::NoSendPlugins, None),
                },
            };
            // A checked file shows whatever the Source does.
            let state = match self.meters[i].meter.file_view() {
                Some(view) => MeterState::Live(view),
                None => state,
            };
            let styling = self.themes.current().styling;
            let activity = if styling.look == Look::Smooth && styling.dim_when_silent {
                self.meters[i].activity.level(now)
            } else {
                1.0
            };
            let slot = &self.meters[i];
            let source = source.filter(|_| slot.show_source_label);
            let picked = match self.listen_to {
                ListenTo::SendPlugins => self.shown_pick(i).map(|pick| pick.id),
                ListenTo::SystemCapture => slot.pick.as_ref().map(|pick| pick.id),
            };
            let window = windows
                .iter_mut()
                .find(|w| w.key == key)
                .expect("placed in a window");
            let overlay = slot.meter.takes_overlay().then(|| OverlayScene {
                picked: match self.listen_to {
                    ListenTo::SendPlugins => slot
                        .overlay
                        .as_ref()
                        .map(|pick| self.overlay_plugin(i).map_or(pick.id, |p| p.id)),
                    ListenTo::SystemCapture => slot.overlay.as_ref().map(|pick| pick.id),
                },
                choices: self
                    .overlay_choices(i)
                    .into_iter()
                    .map(|p| SendPluginItem {
                        id: p.id,
                        label: p.label(),
                        colour: colour(p.colour),
                        pickable: true,
                    })
                    .collect(),
            });
            window.meters.push(MeterScene {
                meter: i,
                overlay,
                frame,
                state,
                source,
                settings: slot.meter.settings(),
                picked,
                show_source_label: slot.show_source_label,
                overrides: slot.overrides.clone(),
                reference: self.reference_scene(slot),
                tonal_balance: self.tonal_balance_scene(i, slot),
                activity,
                hovered,
            });
        }
        let send_plugins = self
            .send_plugins
            .iter()
            .filter(|p| p.state != SendPluginState::Gone)
            .map(|p| SendPluginItem {
                id: p.id,
                label: p.label(),
                colour: colour(p.colour),
                pickable: !p.outdated,
            })
            .collect();
        Scene {
            windows,
            reference_curves: self.curves.names(),
            targets: self.targets.names(),
            target_songs: self
                .targets
                .names()
                .iter()
                .map(|name| {
                    self.targets
                        .get(name)
                        .map(|t| t.songs.iter().map(|s| s.name.clone()).collect())
                        .unwrap_or_default()
                })
                .collect(),
            notes: if note { vec![self.note] } else { Vec::new() },
            palette: self.themes.current().palette.clone(),
            theme: self.themes.scene(),
            presets: self.presets.scene(self.changed_since_opened()),
            missing_displays: self.missing_displays(),
            listen_to: self.listen_to,
            mode: self.mode,
            send_plugins,
            arranging: self.arranging(),
            menu: self.menu,
            settings_open: self.settings_open,
            card: self.onboarding.card(),
            show_in_dock: self.presets.settings.show_in_dock,
            launch_at_login: self.presets.settings.launch_at_login,
            app: self.app,
            max_frame_rate_cap: self.max_frame_rate_cap(),
            bar: scene::BarSettingsScene {
                edge: self.layout.edge,
                thickness: self.layout.thickness,
                screen: self.layout.screen,
                over_fullscreen: self.layout.show_over_fullscreen,
            },
        }
    }

    fn live_state(
        &mut self,
        meter: usize,
        frame: Frame,
        pointer: Option<[f32; 2]>,
        now: Duration,
    ) -> MeterState {
        let pointer = pointer.and_then(|p| frame.locate(p));
        match self.meters[meter]
            .meter
            .view(pointer, now, self.refresh_rate)
        {
            Some(view) => MeterState::Live(view.clone()),
            None => MeterState::Starting,
        }
    }

    /// The "Pick a Send Plugin" list for a Meter in `frame`: one row per
    /// listed Send Plugin that isn't gone, below a title row.
    fn items(&self, frame: Frame) -> Vec<SourceItem> {
        let listed: Vec<&SendPlugin> = self
            .send_plugins
            .iter()
            .filter(|p| p.state != SendPluginState::Gone)
            .collect();
        let row = (1.0 / (listed.len() as f32 + 1.0)).min(PICK_ROW);
        listed
            .iter()
            .enumerate()
            .map(|(i, plugin)| SourceItem {
                id: plugin.id,
                label: plugin.label(),
                colour: colour(plugin.colour),
                pickable: !plugin.outdated,
                frame: Frame {
                    x: frame.x,
                    y: frame.y + frame.height * row * (i as f32 + 1.0),
                    width: frame.width,
                    height: frame.height * row,
                },
            })
            .collect()
    }
}

/// Extra silence after the longest peak hold before the Meters count as settled.
const SETTLE_MARGIN: Duration = Duration::from_millis(500);

/// How long after the last change a Preset is saved.
pub const AUTOSAVE_DELAY: Duration = Duration::from_secs(1);

/// The earlier of two optional times.
fn earliest(a: Option<Duration>, b: Option<Duration>) -> Option<Duration> {
    match (a, b) {
        (Some(a), Some(b)) => Some(a.min(b)),
        (a, b) => a.or(b),
    }
}

/// A whole window, as fractions of itself.
const WHOLE: Frame = Frame {
    x: 0.0,
    y: 0.0,
    width: 1.0,
    height: 1.0,
};

/// The height of a row in the "Pick a Send Plugin" list, as a fraction of the Meter.
const PICK_ROW: f32 = 0.14;

fn colour(rgb: u32) -> Colour {
    Colour::rgb((rgb >> 16) as u8, (rgb >> 8) as u8, rgb as u8)
}

fn feed_silence(meter: &mut Meter, frames: usize) {
    const CHUNK: usize = 4_096;
    let silence = [0.0f32; 2 * CHUNK];
    let mut left = frames;
    while left > 0 {
        let n = left.min(CHUNK);
        meter.process(&silence[..2 * n]);
        left -= n;
    }
}
