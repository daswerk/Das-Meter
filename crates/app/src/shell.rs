//! The platform shell's windows: the Bar and its Pop-outs as the scene lays
//! them out, plus a small window for an open Meter menu and one for the
//! settings panel.
//!
//! The shell is thin: it feeds audio and window events into the app core,
//! makes the windows match the scene, draws when the core says so, and
//! otherwise sleeps.

use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

use dasmeter_core::{
    AppCore, Appearance, BarEnd, Decision, Direction, Edge, Event, ListenTo, MeterScene,
    MeterState, Rect, Scene, SplitId, WindowKey, WindowScene,
};
use winit::application::ApplicationHandler;
use winit::dpi::{LogicalPosition, LogicalSize};
use winit::event::{ElementState, MouseButton, WindowEvent};
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop};
use winit::keyboard::ModifiersState;
use winit::window::{CursorIcon, Window, WindowAttributes, WindowId, WindowLevel};

use crate::Audio;
use crate::gpu::{Gpu, WindowSurface};
use crate::painter::{Painter, UiPaint};
use crate::send_plugins::{LIST_EVERY, SendPluginInput};
use crate::ui::{Request, Surface, Ui};

/// Opens a web page in the default browser.
#[cfg(target_os = "macos")]
fn open_in_browser(url: &str) {
    let _ = std::process::Command::new("/usr/bin/open").arg(url).spawn();
}

/// The card window's size before it measures its contents.
const CARD_SIZE: (f32, f32) = (370.0, 160.0);
/// Privacy & Security ▸ Screen & System Audio Recording.
const PRIVACY_SETTINGS: &str =
    "x-apple.systempreferences:com.apple.preference.security?Privacy_ScreenCapture";

/// How often Send Plugins are listed while on System Capture, for the
/// one-time "is sending" note: rarely, as it wakes an otherwise idle app.
const LIST_ON_CAPTURE_EVERY: Duration = Duration::from_secs(2);

/// The `.dasmeter-preset` files on the command line: Explorer starts the app
/// with the one double-clicked.
#[cfg(not(target_os = "macos"))]
fn launch_files() -> std::sync::mpsc::Receiver<std::path::PathBuf> {
    let (sender, files) = std::sync::mpsc::channel();
    for arg in std::env::args_os().skip(1) {
        let path = std::path::PathBuf::from(arg);
        if crate::sharing::is_preset(&path) {
            let _ = sender.send(path);
        }
    }
    files
}

pub fn run() {
    let event_loop = EventLoop::<()>::with_user_event()
        .build()
        .expect("create the event loop");
    let proxy = event_loop.create_proxy();
    let wake: Arc<dyn Fn() + Send + Sync> = Arc::new(move || {
        let _ = proxy.send_event(());
    });
    let mut shell = Shell {
        start: Instant::now(),
        core: AppCore::new(),
        audio: None,
        #[cfg(target_os = "macos")]
        opened_files: crate::macos::receive_opened_files(wake.clone()),
        #[cfg(not(target_os = "macos"))]
        opened_files: launch_files(),
        wake,
        send_plugins: SendPluginInput::new(),
        send_plugins_listed_at: Duration::ZERO,
        windows: HashMap::new(),
        started: false,
        theme_folder: Vec::new(),
        curve_folder: Vec::new(),
        target_folder: Vec::new(),
        audio_files: None,
        upload_progress: HashMap::new(),
        dropped: Vec::new(),
        theme_scan_at: Duration::ZERO,
        menu_anchor: None,
        modifiers: ModifiersState::empty(),
        arrange_key: crate::arrange_key::ArrangeKey::default(),
        ui_view: None,
        ui_wake: None,
        players: HashMap::new(),
        quieted: Vec::new(),
        system_mute: None,
        frame_log: FrameLog::open(),
        system_mute_failed: false,
        overviews_asked: std::collections::HashSet::new(),
        b_frames: Vec::new(),
        overviews: std::sync::mpsc::channel(),
        #[cfg(target_os = "macos")]
        main_menu: None,
        #[cfg(any(target_os = "macos", windows))]
        maintenance: None,
        #[cfg(target_os = "macos")]
        login_item: None,
    };
    event_loop.run_app(&mut shell).expect("run the event loop");
}

/// What an OS window shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Role {
    /// The Bar or a Pop-out, with its Meters.
    Meters(WindowKey),
    /// The open Meter menu.
    Menu,
    /// The settings panel.
    Settings,
    /// The first-launch card next to the Bar.
    Card,
}

impl Role {
    fn surface(self) -> Surface {
        match self {
            Role::Meters(key) => Surface::Meters(key),
            Role::Menu => Surface::Menu,
            Role::Settings => Surface::Settings,
            Role::Card => Surface::Card,
        }
    }
}

/// What a drag on the Bar changes.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Drag {
    /// The divider after the Bar's n-th Meter.
    Divider(usize),
    /// The Bar's inner edge: its thickness.
    Thickness,
    /// One end of the Bar: its length along the edge.
    End(BarEnd),
    /// A divider between Window mode's panes.
    Split(SplitId, Direction),
    /// The whole Bar, ⌘-dragged off its edge, held at this point (logical
    /// px in the Bar window).
    Move([f32; 2]),
}

/// How often the themes folder is looked at, so a Theme file that comes back
/// (or is edited by hand) is picked up.
const THEME_SCAN_EVERY: Duration = Duration::from_secs(2);

/// How close to a divider or the Bar's inner edge the pointer grabs it, in logical px.
const GRAB: f32 = 6.0;

/// The menu window's size for placing it before its content is measured.
/// (It opens at 1 × 1 px and takes its content's size on its first frame, so
/// nothing bigger flashes up.)
const MENU_SIZE: (f32, f32) = (300.0, 420.0);
const SETTINGS_SIZE: (f32, f32) = (760.0, 720.0);

struct AppWindow {
    role: Role,
    egui: egui_winit::State,
    ui: Ui,
    painter: Painter,
    surface: WindowSurface,
    /// The frame last put on the window from the scene, so a move the window
    /// reports back isn't sent to the core as the user's.
    placed: Option<Rect>,
    /// The frame the user last gave the window, as the core was told. While
    /// the scene has it there, the window is left alone: it may already be
    /// further along in the same drag.
    reported: Option<Rect>,
    on_top: Option<bool>,
    over_fullscreen: Option<bool>,
    occluded: bool,
    /// The pointer in logical pixels inside the window.
    cursor: Option<[f32; 2]>,
    /// The handle under the pointer, and the one being dragged.
    handle: Option<Drag>,
    /// The mouse cursor last asked for.
    cursor_icon: CursorIcon,
    drag: Option<Drag>,
    /// egui had the pointer after the last frame, so it needs one more to let go.
    ui_hot: bool,
    title: String,
    /// The window has had keyboard focus. A new window reports losing focus
    /// before it first gains it, which mustn't close a menu.
    had_focus: bool,
    /// Key presses for egui that came another way (⌘Z from the menu bar).
    keys: Vec<egui::Event>,
    // Dropped last: the surface must go before the window.
    window: Arc<Window>,
}

impl AppWindow {
    fn logical_size(&self) -> [f32; 2] {
        let size = self
            .window
            .inner_size()
            .to_logical::<f32>(self.window.scale_factor());
        [size.width.max(1.0), size.height.max(1.0)]
    }

    /// Where the window is on screen, in logical pixels.
    fn frame(&self) -> Option<Rect> {
        let scale = self.window.scale_factor();
        let position = self.window.outer_position().ok()?.to_logical::<f32>(scale);
        let [width, height] = self.logical_size();
        Some(Rect {
            x: position.x,
            y: position.y,
            width,
            height,
        })
    }

    fn fraction(&self, [x, y]: [f32; 2]) -> [f32; 2] {
        let [width, height] = self.logical_size();
        [x / width, y / height]
    }
}

/// The app icon for a window's title bar and the taskbar: 64×64 RGBA, made
/// by scripts/make-icons.sh.
#[cfg(not(target_os = "macos"))]
fn window_icon() -> Option<winit::window::Icon> {
    const RGBA: &[u8] = include_bytes!("../assets/icon/das-meter-64.rgba");
    winit::window::Icon::from_rgba(RGBA.to_vec(), 64, 64).ok()
}

/// An A/B song's waveform, read in the background: its file and the waveform.
type ReadOverview = (String, dasmeter_core::SongOverview);

struct Shell {
    start: Instant,
    core: AppCore,
    /// System Capture, running only while Listen to is System Capture.
    audio: Option<Audio>,
    wake: Arc<dyn Fn() + Send + Sync>,
    /// `.dasmeter-preset` files Finder opened with the app (elsewhere: the
    /// ones it was started with, as Explorer does), to import.
    opened_files: std::sync::mpsc::Receiver<std::path::PathBuf>,
    send_plugins: SendPluginInput,
    /// When the Send Plugins were last listed while on System Capture.
    send_plugins_listed_at: Duration,
    windows: HashMap<WindowId, AppWindow>,
    started: bool,
    /// The themes, curves and targets folders as last read, and when they're
    /// next looked at.
    theme_folder: crate::theme_files::Signature,
    curve_folder: crate::theme_files::Signature,
    target_folder: crate::theme_files::Signature,
    /// Audio files being analysed for Tonal Balance Meters, started on first use.
    audio_files: Option<crate::audio_files::Uploads>,
    /// Each Meter's files in progress, and those that failed.
    upload_progress: HashMap<usize, dasmeter_core::UploadScene>,
    /// Files dropped on a window since the last pump: where, and the path.
    dropped: Vec<(WindowKey, Option<[f32; 2]>, std::path::PathBuf)>,
    theme_scan_at: Duration,
    /// Where the open menu was right-clicked, on screen.
    menu_anchor: Option<[f32; 2]>,
    /// The modifier keys held: ⌘ (Ctrl elsewhere) drags the Bar around.
    modifiers: ModifiersState,
    /// ⌘Y (Ctrl+Y elsewhere), which arranges the Meters.
    arrange_key: crate::arrange_key::ArrangeKey,
    /// The scene without the Meters' live content, as the menu and panel last drew it.
    ui_view: Option<Scene>,
    /// When an egui layer asked to be drawn again (an animation, a tooltip).
    ui_wake: Option<Duration>,
    /// A/B: each Tonal Balance Meter's song, playing since B was first
    /// chosen (silent while A is heard), and the Send Plugins asked to be
    /// quiet while B plays.
    players: HashMap<usize, crate::playback::Player>,
    quieted: Vec<u64>,
    /// A/B on System Capture: the other apps, muted while B plays.
    system_mute: Option<crate::system_mute::SystemMute>,
    /// Hidden: `DASMETER_FRAME_LOG=<file>` logs each frame's timing.
    frame_log: Option<FrameLog>,
    /// Muting them failed this time B came on (not tried again until A).
    system_mute_failed: bool,
    /// A/B songs whose waveform is being (or was) read, and where the
    /// background reads report back.
    overviews_asked: std::collections::HashSet<String>,
    /// B's song as last taken from its player, for the Spectrum's B layer.
    b_frames: Vec<f32>,
    overviews: (
        std::sync::mpsc::Sender<ReadOverview>,
        std::sync::mpsc::Receiver<ReadOverview>,
    ),
    #[cfg(target_os = "macos")]
    main_menu: Option<crate::main_menu::MainMenu>,
    /// Updates, and on macOS the Send Plugin refresh and uninstall.
    #[cfg(any(target_os = "macos", windows))]
    maintenance: Option<crate::maintenance::Maintenance>,
    /// Launch at Login as last read from or given to macOS.
    #[cfg(target_os = "macos")]
    login_item: Option<bool>,
}

/// Room for a window's title bar and borders around its inner size, in
/// logical pixels (Windows 11's title bar is about 31 at any scale).
const FRAME_ALLOWANCE: [f32; 2] = [16.0, 40.0];
/// The gap kept between a window and the display's usable edge.
const SCREEN_MARGIN: f32 = 12.0;

/// Where a menu of `size` right-clicked at `anchor` goes inside `usable`:
/// below and right of the click, else above or left of it, and moved in
/// where it still doesn't fit.
fn fit_menu([x, y]: [f32; 2], [width, height]: [f32; 2], usable: Rect) -> [f32; 2] {
    let x = if x + width <= usable.right() {
        x
    } else {
        x - width
    };
    let y = if y + height <= usable.bottom() {
        y
    } else {
        y - height
    };
    [
        x.clamp(usable.x, (usable.right() - width).max(usable.x)),
        y.clamp(usable.y, (usable.bottom() - height).max(usable.y)),
    ]
}

/// The settings window's position and inner size: [`SETTINGS_SIZE`] where
/// that fits inside `usable` with its title bar, else smaller, centred.
fn settings_frame(usable: Rect) -> ([f32; 2], [f32; 2]) {
    let room = |extent: f32, allowance: f32| extent - allowance - 2.0 * SCREEN_MARGIN;
    let width = SETTINGS_SIZE
        .0
        .min(room(usable.width, FRAME_ALLOWANCE[0]))
        .max(360.0);
    let height = SETTINGS_SIZE
        .1
        .min(room(usable.height, FRAME_ALLOWANCE[1]))
        .max(240.0);
    let outer = [width + FRAME_ALLOWANCE[0], height + FRAME_ALLOWANCE[1]];
    let at = [
        usable.x + ((usable.width - outer[0]) / 2.0).max(0.0),
        usable.y + ((usable.height - outer[1]) / 2.0).max(0.0),
    ];
    (at, [width, height])
}

fn logical(rect: Rect) -> (LogicalPosition<f64>, LogicalSize<f64>) {
    (
        LogicalPosition::new(f64::from(rect.x), f64::from(rect.y)),
        LogicalSize::new(f64::from(rect.width), f64::from(rect.height)),
    )
}

/// `scene` without what live Meters show: all the menu and the panel depend on.
fn ui_view(scene: &Scene) -> Scene {
    let windows = scene
        .windows
        .iter()
        .map(|window| WindowScene {
            meters: window
                .meters
                .iter()
                .map(|meter| MeterScene {
                    state: MeterState::Starting,
                    frame: meter.frame,
                    meter: meter.meter,
                    source: meter.source.clone(),
                    settings: meter.settings,
                    picked: meter.picked,
                    show_source_label: meter.show_source_label,
                    overrides: meter.overrides.clone(),
                    reference: meter.reference.clone(),
                    tonal_balance: meter.tonal_balance.clone(),
                    overlay: meter.overlay.clone(),
                    activity: 1.0,
                    hovered: false,
                })
                .collect(),
            key: window.key,
            title: window.title.clone(),
            frame: window.frame,
            on_top: window.on_top,
            reserve_space: window.reserve_space,
            over_fullscreen: window.over_fullscreen,
            screen: window.screen,
            edge: window.edge,
            dividers: window.dividers.clone(),
            arrange: None,
        })
        .collect();
    Scene {
        windows,
        reference_curves: scene.reference_curves.clone(),
        targets: scene.targets.clone(),
        target_songs: scene.target_songs.clone(),
        notes: Vec::new(),
        palette: scene.palette.clone(),
        theme: scene.theme.clone(),
        presets: scene.presets.clone(),
        missing_displays: scene.missing_displays.clone(),
        listen_to: scene.listen_to,
        mode: scene.mode,
        send_plugins: scene.send_plugins.clone(),
        arranging: scene.arranging,
        menu: scene.menu,
        settings_open: scene.settings_open,
        card: scene.card.clone(),
        show_in_dock: scene.show_in_dock,
        launch_at_login: scene.launch_at_login,
        app: scene.app,
        max_frame_rate_cap: scene.max_frame_rate_cap,
        bar: scene.bar,
    }
}

fn appearance(theme: winit::window::Theme) -> Appearance {
    match theme {
        winit::window::Theme::Light => Appearance::Light,
        winit::window::Theme::Dark => Appearance::Dark,
    }
}

fn close(a: Rect, b: Rect) -> bool {
    (a.x - b.x).abs() < 1.0
        && (a.y - b.y).abs() < 1.0
        && (a.width - b.width).abs() < 1.0
        && (a.height - b.height).abs() < 1.0
}

impl Shell {
    fn now(&self) -> Duration {
        self.start.elapsed()
    }

    /// Feeds the active Source's audio into the core, starting System Capture
    /// or pausing it to follow Listen to. Returns when to pump again, if a
    /// timer is needed (Send Plugins can't wake the app).
    fn pump(&mut self, now: Duration) -> Option<Duration> {
        match self.core.listen_to() {
            ListenTo::SystemCapture => {
                self.send_plugins.stop();
                // B playing: the Send Plugins it quiets need the app's heartbeat.
                let keep_alive = !self.quieted.is_empty();
                if keep_alive {
                    self.send_plugins.keep_alive(self.start + now);
                }
                // Before Start listening (first launch), nothing is captured,
                // so the macOS prompt only follows the welcome card.
                if self.core.may_capture() {
                    let wake = self.wake.clone();
                    let audio = self
                        .audio
                        .get_or_insert_with(|| Audio::start(move || wake()));
                    audio.pump(&mut self.core, now);
                } else {
                    self.audio = None;
                }
                // Look for a sending Send Plugin now and then, for the
                // one-time note.
                if !self.core.wants_send_plugins_listed() {
                    return keep_alive.then_some(now + LIST_EVERY);
                }
                if now >= self.send_plugins_listed_at + LIST_ON_CAPTURE_EVERY {
                    self.send_plugins_listed_at = now;
                    self.send_plugins
                        .pump(&mut self.core, now, self.start + now);
                }
                let next = self.send_plugins_listed_at + LIST_ON_CAPTURE_EVERY;
                Some(if keep_alive {
                    next.min(now + LIST_EVERY)
                } else {
                    next
                })
            }
            ListenTo::SendPlugins => {
                // System Capture pauses while listening to Send Plugins.
                self.audio = None;
                self.send_plugins
                    .pump(&mut self.core, now, self.start + now);
                let every = if self.send_plugins.listening() {
                    self.core.frame_interval()
                } else {
                    LIST_EVERY
                };
                Some(now + every)
            }
        }
    }

    fn find(&self, role: Role) -> Option<WindowId> {
        self.windows
            .iter()
            .find(|(_, w)| w.role == role)
            .map(|(id, _)| *id)
    }

    fn open(&mut self, event_loop: &ActiveEventLoop, role: Role, attributes: WindowAttributes) {
        // On Windows and Linux the window brings its own icon (title bar,
        // taskbar); a macOS app takes its icon from the bundle.
        #[cfg(not(target_os = "macos"))]
        let attributes = attributes.with_window_icon(window_icon());
        let window = match event_loop.create_window(attributes) {
            Ok(window) => Arc::new(window),
            Err(error) => {
                eprintln!("Das-Meter couldn't open a window: {error}");
                return;
            }
        };
        let (gpu, surface) = match pollster::block_on(Gpu::for_window(window.clone())) {
            Ok(gpu) => gpu,
            Err(error) => {
                eprintln!("Das-Meter needs a GPU it can draw with: {error}");
                event_loop.exit();
                return;
            }
        };
        let painter = Painter::new(gpu);
        let ui = Ui::new();
        ui.use_fonts(painter.text.font_system.db());
        let egui = egui_winit::State::new(
            ui.ctx.clone(),
            egui::ViewportId::ROOT,
            &window,
            Some(window.scale_factor() as f32),
            window.theme(),
            Some(painter.gpu.device.limits().max_texture_dimension_2d as usize),
        );
        window.request_redraw();
        if let Some(theme) = window.theme() {
            let now = self.now();
            self.core
                .handle(Event::SystemAppearance(appearance(theme)), now);
        }
        self.windows.insert(
            window.id(),
            AppWindow {
                role,
                egui,
                ui,
                painter,
                surface,
                placed: None,
                reported: None,
                on_top: None,
                over_fullscreen: None,
                occluded: false,
                cursor: None,
                handle: None,
                cursor_icon: CursorIcon::Default,
                drag: None,
                ui_hot: false,
                title: String::new(),
                had_focus: false,
                keys: Vec::new(),
                window,
            },
        );
    }

    fn attributes_for(scene: &WindowScene) -> WindowAttributes {
        // See-through when the Theme's background opacity is below 100 %.
        let mut attributes = Window::default_attributes()
            .with_title(scene.title.clone())
            .with_transparent(true);
        if let Some(frame) = scene.frame {
            let (position, size) = logical(frame);
            attributes = attributes.with_position(position).with_inner_size(size);
        } else {
            attributes = attributes.with_inner_size(LogicalSize::new(1200.0, 180.0));
        }
        match scene.key {
            // The Bar is a borderless strip; its edges are its handles.
            WindowKey::Bar => attributes.with_decorations(false).with_resizable(false),
            WindowKey::PopOut(_) => attributes
                .with_min_inner_size(LogicalSize::new(160.0, 120.0))
                .with_resizable(true),
            WindowKey::Main => {
                let attributes = attributes
                    .with_min_inner_size(LogicalSize::new(400.0, 250.0))
                    .with_resizable(true);
                if scene.frame.is_none() {
                    attributes.with_inner_size(LogicalSize::new(1200.0, 720.0))
                } else {
                    attributes
                }
            }
        }
    }

    /// Puts the Pop-outs back in front of the Bar or Window, which may be
    /// large enough to hide them, without giving them the keyboard. They
    /// stay normal windows: other apps' windows still go in front of them.
    fn raise_pop_outs(&self) {
        let pop_outs = self
            .windows
            .values()
            .filter(|w| matches!(w.role, Role::Meters(WindowKey::PopOut(_))))
            .filter(|w| w.on_top != Some(true))
            .map(|w| &*w.window);
        #[cfg(target_os = "macos")]
        crate::macos::order_front(pop_outs);
        // Through the topmost level and back puts a window in front without
        // activating it.
        #[cfg(windows)]
        for window in pop_outs {
            window.set_window_level(WindowLevel::AlwaysOnTop);
            window.set_window_level(WindowLevel::Normal);
        }
        #[cfg(not(any(target_os = "macos", windows)))]
        drop(pop_outs);
    }

    /// Makes the OS windows match the scene: opens, places and closes them.
    fn sync_windows(&mut self, event_loop: &ActiveEventLoop) {
        let Some(scene) = self.core.scene().cloned() else {
            return;
        };
        // Meter windows.
        let mut lowered = false;
        for window_scene in &scene.windows {
            let role = Role::Meters(window_scene.key);
            if self.find(role).is_none() {
                self.open(event_loop, role, Shell::attributes_for(window_scene));
            }
            let Some(id) = self.find(role) else { continue };
            let app = self.windows.get_mut(&id).expect("found");
            if let Some(frame) = window_scene.frame {
                if app.reported.is_none_or(|r| !close(r, frame)) {
                    app.reported = None;
                    let current = app.frame();
                    if app.placed != Some(frame) && current.is_none_or(|c| !close(c, frame)) {
                        let (position, size) = logical(frame);
                        app.window.set_outer_position(position);
                        let _ = app.window.request_inner_size(size);
                    }
                }
                app.placed = Some(frame);
            }
            if app.on_top != Some(window_scene.on_top) {
                app.window.set_window_level(if window_scene.on_top {
                    WindowLevel::AlwaysOnTop
                } else {
                    WindowLevel::Normal
                });
                lowered |= app.on_top == Some(true)
                    && matches!(window_scene.key, WindowKey::Bar | WindowKey::Main);
                app.on_top = Some(window_scene.on_top);
            }
            if app.over_fullscreen != Some(window_scene.over_fullscreen) {
                #[cfg(target_os = "macos")]
                crate::macos::set_over_fullscreen(&app.window, window_scene.over_fullscreen);
                app.over_fullscreen = Some(window_scene.over_fullscreen);
            }
            if app.title != window_scene.title {
                app.window.set_title(&window_scene.title);
                app.title.clone_from(&window_scene.title);
            }
        }
        // No longer floating, the Bar or Window lands in front of the normal
        // windows.
        if lowered {
            self.raise_pop_outs();
        }
        // The Dock icon follows Show in Dock, and goes while a window shows
        // over fullscreen apps (the menu bar icon stays).
        #[cfg(target_os = "macos")]
        crate::macos::set_dock_icon(
            scene.show_in_dock && !scene.windows.iter().any(|w| w.over_fullscreen),
        );
        let gone: Vec<WindowId> = self
            .windows
            .iter()
            .filter(|(_, w)| match w.role {
                Role::Meters(key) => !scene.windows.iter().any(|s| s.key == key),
                Role::Menu => scene.menu.is_none(),
                Role::Settings => !scene.settings_open,
                Role::Card => scene.card.is_none(),
            })
            .map(|(id, _)| *id)
            .collect();
        for id in gone {
            self.windows.remove(&id);
        }

        // The Meter menu, where it was right-clicked.
        if let Some(menu) = scene.menu {
            let parent = self
                .find(Role::Meters(menu.window))
                .and_then(|id| self.windows[&id].frame());
            if let Some(parent) = parent {
                let anchor = [
                    parent.x + menu.at[0] * parent.width,
                    parent.y + menu.at[1] * parent.height,
                ];
                self.menu_anchor = Some(anchor);
                let size = self
                    .find(Role::Menu)
                    .map_or([MENU_SIZE.0, MENU_SIZE.1], |id| {
                        self.windows[&id].logical_size()
                    });
                let at = self.menu_position(anchor, size);
                match self.find(Role::Menu) {
                    Some(id) => self.windows[&id].window.set_outer_position(at),
                    None => {
                        let attributes = Window::default_attributes()
                            .with_title("Meter menu")
                            .with_decorations(false)
                            .with_resizable(false)
                            .with_window_level(WindowLevel::AlwaysOnTop)
                            .with_position(at)
                            .with_inner_size(LogicalSize::new(1.0, 1.0));
                        self.open(event_loop, Role::Menu, attributes);
                    }
                }
            }
        }
        // The first-launch card, next to the Bar.
        if scene.card.is_some() {
            let size = self
                .find(Role::Card)
                .map_or([CARD_SIZE.0, CARD_SIZE.1], |id| {
                    self.windows[&id].logical_size()
                });
            if let Some(at) = self.card_position(size) {
                match self.find(Role::Card) {
                    Some(id) => self.windows[&id].window.set_outer_position(at),
                    None => {
                        let attributes = Window::default_attributes()
                            .with_title("Das-Meter")
                            .with_decorations(false)
                            .with_resizable(false)
                            .with_window_level(WindowLevel::AlwaysOnTop)
                            .with_position(at)
                            .with_inner_size(LogicalSize::new(CARD_SIZE.0, CARD_SIZE.1));
                        self.open(event_loop, Role::Card, attributes);
                    }
                }
            }
        }
        if scene.settings_open && self.find(Role::Settings).is_none() {
            let mut attributes = Window::default_attributes()
                .with_title("Das-Meter Settings")
                .with_min_inner_size(LogicalSize::new(360.0, 240.0));
            match self.usable_area() {
                // As large as asked for, if it fits above the taskbar, and centred.
                Some(usable) => {
                    let (at, [width, height]) = settings_frame(usable);
                    attributes = attributes
                        .with_inner_size(LogicalSize::new(width, height))
                        .with_position(LogicalPosition::new(f64::from(at[0]), f64::from(at[1])));
                }
                None => {
                    attributes = attributes
                        .with_inner_size(LogicalSize::new(SETTINGS_SIZE.0, SETTINGS_SIZE.1));
                }
            }
            self.open(event_loop, Role::Settings, attributes);
        }
        // The settings stay above a Bar or Window that floats on top.
        let above = scene.windows.iter().any(|w| w.on_top);
        if let Some(id) = self.find(Role::Settings) {
            let app = self.windows.get_mut(&id).expect("found");
            if app.on_top != Some(above) {
                #[cfg(target_os = "macos")]
                crate::macos::set_above_floating(&app.window, above);
                #[cfg(not(target_os = "macos"))]
                app.window.set_window_level(if above {
                    WindowLevel::AlwaysOnTop
                } else {
                    WindowLevel::Normal
                });
                app.on_top = Some(above);
            }
        }
        // The menu and the panel show settings, not audio: they redraw only
        // when what they show changes.
        let ui_view = ui_view(&scene);
        let ui_changed = self.ui_view.as_ref() != Some(&ui_view);
        self.ui_view = Some(ui_view);
        for app in self.windows.values() {
            if matches!(app.role, Role::Meters(_)) || ui_changed {
                app.window.request_redraw();
            }
        }
    }

    fn draw(&mut self, id: WindowId) {
        let now = self.now();
        let Some(app) = self.windows.get_mut(&id) else {
            return;
        };
        let Some(frame) = app.surface.frame(&app.painter.gpu) else {
            app.window.request_redraw();
            return;
        };
        // The frame is ready just after a refresh: the scrolling Meters move
        // to now, so every frame is placed at the same point of the rhythm.
        let acquired = self.start.elapsed();
        self.core.retime(acquired);
        let view = frame
            .texture
            .create_view(&wgpu::TextureViewDescriptor::default());
        let mut actions = crate::ui::Actions::new();
        let ui = self.core.scene().map(|scene| {
            let mut input = app.egui.take_egui_input(&app.window);
            input.events.append(&mut app.keys);
            let (mut output, done) = app.ui.run(input, scene, app.role.surface());
            actions = done;
            let platform = std::mem::take(&mut output.platform_output);
            app.egui.handle_platform_output(&app.window, platform);
            let delay = output
                .viewport_output
                .get(&egui::ViewportId::ROOT)
                .map(|viewport| viewport.repaint_delay);
            // egui asks for a repaint after a delay (an animation, a tooltip); a
            // very long one means it has nothing to show.
            if let Some(delay) = delay.filter(|d| *d < Duration::from_secs(60)) {
                let at = now + delay;
                self.ui_wake = Some(self.ui_wake.map_or(at, |w| w.min(at)));
            }
            UiPaint::new(&app.ui.ctx, output)
        });
        app.ui_hot = app.ui.ctx.is_pointer_over_egui();
        let key = match app.role {
            Role::Meters(key) => Some(key),
            _ => None,
        };
        app.painter.paint(
            self.core.scene(),
            key,
            app.window.scale_factor() as f32,
            &view,
            ui,
        );
        app.window.pre_present_notify();
        app.painter.gpu.queue.present(frame);
        if let Some(log) = &mut self.frame_log {
            log.frame(now, acquired, self.start.elapsed(), self.core.scene());
        }
        // The card takes the size of what it shows, and moves to stay next to the Bar.
        if let (Role::Card, Some(size)) = (app.role, app.ui.content_size) {
            let [width, height] = app.logical_size();
            if (size.x - width).abs() > 1.0 || (size.y - height).abs() > 1.0 {
                app.window.request_redraw();
                let _ = app
                    .window
                    .request_inner_size(LogicalSize::new(size.x, size.y));
                if let Some(at) = self.card_position([size.x, size.y]) {
                    self.windows[&id].window.set_outer_position(at);
                }
            }
        }
        let Some(app) = self.windows.get_mut(&id) else {
            return;
        };
        // A menu window takes the size of what it shows.
        if let (Role::Menu, Some(size)) = (app.role, app.ui.content_size) {
            let [width, height] = app.logical_size();
            if (size.x - width).abs() > 1.0 || (size.y - height).abs() > 1.0 {
                app.window.request_redraw();
                let _ = app
                    .window
                    .request_inner_size(LogicalSize::new(size.x, size.y));
                if let Some(anchor) = self.menu_anchor {
                    let at = self.menu_position(anchor, [size.x, size.y]);
                    self.windows[&id].window.set_outer_position(at);
                }
            }
        }
        let requests = std::mem::take(&mut actions.requests);
        for action in actions {
            // A/B goes to the player and the Send Plugins at once, not at
            // the next frame.
            if let Event::ListenB { meter, b } = action {
                self.switch_ab(meter, b);
            }
            self.core.handle(action, now);
        }
        for request in requests {
            match request {
                Request::RenamePreset { index, name } => {
                    self.core
                        .handle(Event::RenamePreset { index, name: &name }, now);
                }
                Request::RenameTheme { index, name } => {
                    self.core.handle(
                        Event::RenameTheme {
                            theme: index,
                            name: &name,
                        },
                        now,
                    );
                }
                Request::SaveReferenceCurve { meter, name } => {
                    self.core
                        .handle(Event::SaveReferenceCurve { meter, name: &name }, now);
                }
                Request::ShowReferenceCurve { meter, name } => {
                    self.core.handle(
                        Event::ShowReferenceCurve {
                            meter,
                            name: name.as_deref(),
                        },
                        now,
                    );
                }
                Request::ChooseTarget { meter, name } => {
                    self.core.handle(
                        Event::ChooseTarget {
                            meter,
                            name: name.as_deref(),
                        },
                        now,
                    );
                }
                Request::AddLearnedSong {
                    meter,
                    target,
                    song,
                } => {
                    self.core.handle(
                        Event::AddLearnedSong {
                            meter,
                            target: &target,
                            song: &song,
                        },
                        now,
                    );
                }
                Request::RemoveTargetSong { target, song } => {
                    self.core.handle(
                        Event::RemoveTargetSong {
                            target: &target,
                            song,
                        },
                        now,
                    );
                }
                Request::AddTargetFiles { meter } => {
                    let picked = rfd::FileDialog::new()
                        .set_title("Add songs to the Target")
                        .add_filter("Audio", crate::audio_files::EXTENSIONS)
                        .pick_files();
                    if let Some(files) = picked {
                        self.add_target_files(meter, files, now);
                    }
                }
                Request::CompareFile { meter } => {
                    let picked = rfd::FileDialog::new()
                        .set_title("Compare a file")
                        .add_filter("Audio", crate::audio_files::EXTENSIONS)
                        .pick_file();
                    if let Some(file) = picked {
                        self.analyse_files(
                            meter,
                            crate::audio_files::Purpose::Compare,
                            vec![file],
                            now,
                        );
                    }
                }
                Request::CheckFile { meter } => {
                    let picked = rfd::FileDialog::new()
                        .set_title("Check a file")
                        .add_filter("Audio", crate::audio_files::EXTENSIONS)
                        .pick_file();
                    if let Some(file) = picked {
                        self.check_file(meter, file, now);
                    }
                }
                Request::DismissUpload { meter } => {
                    self.upload_progress.remove(&meter);
                    self.core.handle(
                        Event::UploadProgress {
                            meter,
                            progress: None,
                        },
                        now,
                    );
                }
                Request::ShowPresetInFolder { file_name } => {
                    crate::preset_files::show_in_folder(&file_name);
                }
                Request::ExportPreset => crate::sharing::export(&self.core),
                Request::ImportPreset => crate::sharing::import_chosen(&mut self.core, now),
                Request::InstallSendPlugin => {
                    #[cfg(target_os = "macos")]
                    crate::maintenance::install_send_plugin();
                }
                Request::Learn(topic) => self.open_url(&topic.url()),
                Request::OpenPrivacySettings => self.open_url(PRIVACY_SETTINGS),
                Request::CheckForUpdates =>
                {
                    #[cfg(windows)]
                    if let Some(maintenance) = &mut self.maintenance {
                        maintenance.check_now(&mut self.core, now);
                    }
                }
                Request::Update =>
                {
                    #[cfg(windows)]
                    if let Some(maintenance) = &mut self.maintenance {
                        maintenance.update();
                    }
                }
            }
        }
    }

    /// Keeps macOS's login item and the setting in step: at launch the
    /// setting follows macOS (the user may have changed it in System
    /// Settings); after that macOS follows the setting.
    #[cfg(target_os = "macos")]
    fn sync_launch_at_login(&mut self, now: Duration) {
        let wanted = self.core.launch_at_login();
        match self.login_item {
            None => {
                let actual = crate::macos::launch_at_login();
                self.login_item = Some(actual);
                if actual != wanted {
                    self.core.handle(Event::SetLaunchAtLogin(actual), now);
                }
            }
            Some(applied) if applied != wanted => match crate::macos::set_launch_at_login(wanted) {
                Ok(()) => self.login_item = Some(wanted),
                Err(error) => {
                    eprintln!("Das-Meter couldn't change Launch at Login: {error}");
                    self.core.handle(Event::SetLaunchAtLogin(applied), now);
                }
            },
            Some(_) => {}
        }
    }

    /// Opens a web page (or a System Settings pane) in the default app.
    fn open_url(&self, url: &str) {
        if let Some(app) = self.windows.values().next() {
            app.ui.ctx.open_url(egui::OpenUrl::new_tab(url));
            app.window.request_redraw();
        }
    }

    /// Where the card goes: next to the Bar, on the side facing the rest of
    /// the display, or inside the Window's top-left corner.
    fn card_position(&self, [width, height]: [f32; 2]) -> Option<LogicalPosition<f64>> {
        const GAP: f32 = 8.0;
        let window = self
            .core
            .scene()?
            .windows
            .iter()
            .find(|w| matches!(w.key, WindowKey::Bar | WindowKey::Main))?;
        let frame = self
            .find(Role::Meters(window.key))
            .and_then(|id| self.windows[&id].frame())
            .or(window.frame)?;
        let (x, y) = match window.edge {
            Some(Edge::Top) => (frame.x + 2.0 * GAP, frame.bottom() + GAP),
            Some(Edge::Bottom) => (frame.x + 2.0 * GAP, frame.y - height - GAP),
            Some(Edge::Left) => (frame.right() + GAP, frame.y + 2.0 * GAP),
            Some(Edge::Right) => (frame.x - width - GAP, frame.y + 2.0 * GAP),
            None => (frame.x + 2.0 * GAP, frame.y + 4.0 * GAP),
        };
        Some(LogicalPosition::new(f64::from(x), f64::from(y)))
    }

    /// Where a menu of `size` opened at `anchor` goes: below and right of it,
    /// or above or left where the display ends.
    fn menu_position(&self, anchor: [f32; 2], size: [f32; 2]) -> LogicalPosition<f64> {
        let [x, y] = match self.usable_area() {
            Some(usable) => fit_menu(anchor, size, usable),
            None => anchor,
        };
        LogicalPosition::new(f64::from(x), f64::from(y))
    }

    /// The part of the display the windows may use: the core's, else (if no
    /// display was reported yet) the one a window of ours is on.
    fn usable_area(&self) -> Option<Rect> {
        if let Some(display) = self.core.display() {
            return Some(display.usable);
        }
        #[cfg(not(target_os = "macos"))]
        {
            self.windows
                .values()
                .find_map(|app| app.window.current_monitor())
                .map(|monitor| crate::screens::display(&monitor).usable)
        }
        #[cfg(target_os = "macos")]
        None
    }

    /// Reads the themes, curves and targets folders into the core if they
    /// changed since last time.
    fn scan_themes(&mut self, now: Duration) {
        use crate::theme_files::{self as files, Folder};
        self.theme_scan_at = now + THEME_SCAN_EVERY;
        let signature = files::signature(Folder::Themes);
        if signature != self.theme_folder || now == Duration::ZERO {
            self.theme_folder = signature;
            let read = files::read(Folder::Themes);
            self.core.handle(Event::ThemeFiles(&read), now);
        }
        let signature = files::signature(Folder::Curves);
        if signature != self.curve_folder || now == Duration::ZERO {
            self.curve_folder = signature;
            let read = files::read(Folder::Curves);
            self.core.handle(Event::CurveFiles(&read), now);
        }
        let signature = files::signature(Folder::Targets);
        if signature != self.target_folder || now == Duration::ZERO {
            self.target_folder = signature;
            let read = files::read(Folder::Targets);
            self.core.handle(Event::TargetFiles(&read), now);
        }
    }

    /// Carries out the Preset writes, trashing and settings the core asked for.
    fn save_presets(&mut self) {
        let ops = self.core.take_preset_ops();
        if !ops.is_empty() {
            crate::preset_files::apply(ops);
        }
    }

    /// Saves Theme, Reference curve and Target edits the core made, and
    /// remembers the folders as written.
    fn save_themes(&mut self) {
        use crate::theme_files::{self as files, Folder};
        let writes = self.core.take_writes();
        if !writes.is_empty() {
            files::write(Folder::Themes, &writes);
            self.theme_folder = files::signature(Folder::Themes);
        }
        let writes = self.core.take_curve_writes();
        if !writes.is_empty() {
            files::write(Folder::Curves, &writes);
            self.curve_folder = files::signature(Folder::Curves);
        }
        let writes = self.core.take_target_writes();
        if !writes.is_empty() {
            files::write(Folder::Targets, &writes);
            self.target_folder = files::signature(Folder::Targets);
        }
    }

    /// The display the Bar lives on, and the refresh rate the frames follow.
    fn report_display(&mut self, event_loop: &ActiveEventLoop) {
        let now = self.now();
        #[cfg(target_os = "macos")]
        let screens = {
            let _ = event_loop;
            crate::macos::screens()
        };
        #[cfg(not(target_os = "macos"))]
        let screens = crate::screens::screens(event_loop);
        if !screens.is_empty() {
            self.core.handle(Event::Screens(&screens), now);
        }
        // The Bar's display, else the main window's: the frame pacing follows it.
        let rate = [WindowKey::Bar, WindowKey::Main]
            .into_iter()
            .filter_map(|key| self.find(Role::Meters(key)))
            .find_map(|id| self.windows[&id].window.current_monitor())
            .and_then(|monitor| monitor.refresh_rate_millihertz());
        if let Some(millihertz) = rate {
            self.core
                .handle(Event::DisplayRefreshRate((millihertz + 500) / 1000), now);
        }
    }

    /// A/B: plays each Tonal Balance Meter's song while it's on B (at the
    /// gain that matches the mix), silent but running on while on A, and
    /// asks the Send Plugin it listens to for silence while B plays.
    fn sync_ab(&mut self) {
        let Some(scene) = self.core.scene() else {
            return;
        };
        let on_send_plugins = scene.listen_to == dasmeter_core::ListenTo::SendPlugins;
        let any_b = scene.windows.iter().flat_map(|w| &w.meters).any(|m| {
            m.tonal_balance
                .as_ref()
                .and_then(|t| t.ab.as_ref())
                .is_some_and(|ab| ab.b)
        });
        // On System Capture the whole DAW is heard: B quiets every Send
        // Plugin (put one on the master to hear the song alone). Listed now
        // so the first B finds them.
        if any_b && !on_send_plugins {
            self.send_plugins.keep_alive(self.start + self.now());
        }
        let everyone = self.send_plugins.ids();
        let wanted: Vec<(usize, dasmeter_core::AbScene, Option<u64>)> = scene
            .windows
            .iter()
            .flat_map(|w| &w.meters)
            .filter_map(|m| {
                let ab = m.tonal_balance.as_ref()?.ab.clone()?;
                Some((m.meter, ab, m.picked.filter(|_| on_send_plugins)))
            })
            .collect();
        // Waveforms still to read, in the background.
        for (_, ab, _) in &wanted {
            if ab.overview.is_none() && self.overviews_asked.insert(ab.file.clone()) {
                let (file, report, wake) =
                    (ab.file.clone(), self.overviews.0.clone(), self.wake.clone());
                let _ = std::thread::Builder::new()
                    .name("A/B waveform".into())
                    .spawn(move || {
                        let path = std::path::PathBuf::from(&file);
                        if let Ok(overview) = crate::audio_files::overview(&path) {
                            let _ = report.send((file, overview));
                            wake();
                        }
                    });
            }
        }
        // A song (or a region of it) that's no longer picked stops.
        self.players.retain(|meter, player| {
            wanted.iter().any(|(m, ab, _)| {
                m == meter && ab.file == player.file() && ab.region == player.region()
            })
        });
        // The song runs, silent on A, as soon as there's one: switching is
        // then only a fade, never the wait for a stream to open.
        for (meter, ab, _) in &wanted {
            if !self.players.contains_key(meter) {
                match crate::playback::Player::start(&ab.file, ab.region) {
                    Ok(player) => {
                        self.players.insert(*meter, player);
                    }
                    Err(reason) => eprintln!("A/B: {reason}"),
                }
            }
            if let Some(player) = self.players.get(meter) {
                player.set_gain(10f32.powf(ab.gain_db / 20.0), ab.b);
            }
            // Where B is, for the playhead on the waveform.
            let position = self
                .players
                .get(meter)
                .filter(|_| ab.b)
                .and_then(|p| p.position(ab.overview.as_ref().map(|o| o.seconds)));
            if position != ab.position {
                let now = self.now();
                self.core.handle(
                    Event::AbPosition {
                        meter: *meter,
                        seconds: position,
                    },
                    now,
                );
            }
        }
        let muted_system = self.mute_system(any_b && !on_send_plugins);
        let quiet: Vec<u64> = if on_send_plugins {
            wanted
                .iter()
                .filter(|(_, ab, _)| ab.b)
                .filter_map(|(_, _, picked)| *picked)
                .collect()
        } else if any_b && !muted_system {
            everyone
        } else {
            Vec::new()
        };
        for id in self.quieted.iter().filter(|id| !quiet.contains(id)) {
            self.send_plugins.set_muted(*id, false);
        }
        for id in &quiet {
            self.send_plugins.set_muted(*id, true);
        }
        self.quieted = quiet;
    }

    /// A/B switched on `meter`: the song fades in or out and the Send
    /// Plugins go quiet or play again right away, before the next frame
    /// brings the rest ([`Shell::sync_ab`]).
    fn switch_ab(&mut self, meter: usize, b: bool) {
        let Some(scene) = self.core.scene() else {
            return;
        };
        let Some(m) = scene
            .windows
            .iter()
            .flat_map(|w| &w.meters)
            .find(|m| m.meter == meter)
        else {
            return;
        };
        let Some(ab) = m.tonal_balance.as_ref().and_then(|t| t.ab.as_ref()) else {
            return;
        };
        let on_send_plugins = scene.listen_to == dasmeter_core::ListenTo::SendPlugins;
        let (picked, gain) = (m.picked, 10f32.powf(ab.gain_db / 20.0));
        // Another Meter still on B keeps the rest of the computer quiet.
        let any_b = b
            || scene.windows.iter().flat_map(|w| &w.meters).any(|other| {
                other.meter != meter
                    && other
                        .tonal_balance
                        .as_ref()
                        .and_then(|t| t.ab.as_ref())
                        .is_some_and(|ab| ab.b)
            });
        let muted_system = !on_send_plugins && self.mute_system(any_b);
        let quiet = if on_send_plugins {
            picked.into_iter().collect()
        } else if muted_system || !b {
            Vec::new()
        } else {
            // Listed now if they weren't yet, so the first B finds them.
            let now = self.now();
            self.send_plugins.keep_alive(self.start + now);
            self.send_plugins.ids()
        };
        if let Some(player) = self.players.get(&meter) {
            player.set_gain(gain, b);
        }
        for id in self.quieted.iter().filter(|id| !quiet.contains(id)) {
            self.send_plugins.set_muted(*id, false);
        }
        for id in &quiet {
            self.send_plugins.set_muted(*id, b);
        }
        self.quieted = if b { quiet } else { Vec::new() };
    }

    /// On System Capture B quiets the rest of the computer (the DAW too),
    /// so the song is heard alone. Whether the other apps are muted now;
    /// where that can't be done, B falls back to quieting the Send Plugins.
    fn mute_system(&mut self, mute: bool) -> bool {
        if !mute {
            self.system_mute = None;
            self.system_mute_failed = false;
            return false;
        }
        // Tried once each time B comes on: where it can't, it won't next frame either.
        if self.system_mute.is_none() && !self.system_mute_failed {
            match crate::system_mute::SystemMute::start() {
                Ok(muted) => self.system_mute = Some(muted),
                Err(reason) => {
                    eprintln!("A/B: {reason}");
                    self.system_mute_failed = true;
                }
            }
        }
        self.system_mute.is_some()
    }

    /// Whether any window with Meters can be seen.
    fn report_visible(&mut self) {
        let visible = self
            .windows
            .values()
            .any(|w| matches!(w.role, Role::Meters(_)) && !w.occluded);
        let now = self.now();
        self.core.handle(Event::Visible(visible), now);
    }

    /// The Bar's handle under `cursor` (logical px in the Bar window).
    fn handle_at(&self, scene: &Scene, app: &AppWindow, [x, y]: [f32; 2]) -> Option<Drag> {
        if app.role == Role::Meters(WindowKey::Main) {
            let main = scene.windows.iter().find(|w| w.key == WindowKey::Main)?;
            let [width, height] = app.logical_size();
            return main.dividers.iter().find_map(|d| {
                let a = d.area;
                let (left, top) = (a.x * width, a.y * height);
                let (right, bottom) = ((a.x + a.width) * width, (a.y + a.height) * height);
                let near = match d.direction {
                    Direction::SideBySide => {
                        let at = left + d.ratio * a.width * width;
                        (x - at).abs() < GRAB && (top..bottom).contains(&y)
                    }
                    Direction::Stacked => {
                        let at = top + d.ratio * a.height * height;
                        (y - at).abs() < GRAB && (left..right).contains(&x)
                    }
                };
                near.then_some(Drag::Split(d.split, d.direction))
            });
        }
        let bar = scene.windows.iter().find(|w| w.key == WindowKey::Bar)?;
        let edge = bar.edge?;
        let [width, height] = app.logical_size();
        let inner_edge = match edge {
            Edge::Bottom => y < GRAB,
            Edge::Top => y > height - GRAB,
            Edge::Left => x > width - GRAB,
            Edge::Right => x < GRAB,
        };
        if inner_edge {
            return Some(Drag::Thickness);
        }
        let (along, length) = if edge.horizontal() {
            (x, width)
        } else {
            (y, height)
        };
        if along < GRAB {
            return Some(Drag::End(BarEnd::Start));
        }
        if along > length - GRAB {
            return Some(Drag::End(BarEnd::End));
        }
        let n = bar.meters.len();
        bar.meters
            .iter()
            .take(n.saturating_sub(1))
            .enumerate()
            .find_map(|(i, m)| {
                let end = if edge.horizontal() {
                    m.frame.x + m.frame.width
                } else {
                    m.frame.y + m.frame.height
                };
                ((end * length - along).abs() < GRAB).then_some(Drag::Divider(i))
            })
    }

    /// A drag on the Bar moved to `cursor` (logical px in the Bar window).
    fn dragged(&mut self, drag: Drag, id: WindowId, [x, y]: [f32; 2]) {
        let now = self.now();
        let app = &self.windows[&id];
        let [width, height] = app.logical_size();
        if let Drag::Split(split, direction) = drag {
            let at = match direction {
                Direction::SideBySide => x / width,
                Direction::Stacked => y / height,
            };
            self.core.handle(Event::MoveSplit { split, at }, now);
            return;
        }
        let Some(scene) = self.core.scene() else {
            return;
        };
        let Some(bar) = scene.windows.iter().find(|w| w.key == WindowKey::Bar) else {
            return;
        };
        let (Some(edge), Some(frame)) = (bar.edge, bar.frame.or(app.frame())) else {
            return;
        };
        let event = match drag {
            Drag::Move([held_x, held_y]) => {
                // Measured on screen: the window moves while it's dragged.
                let Some(window) = app.frame() else { return };
                Event::MoveBar {
                    to: [window.x + x - held_x, window.y + y - held_y],
                }
            }
            Drag::Divider(divider) => Event::MoveDivider {
                divider,
                at: if edge.horizontal() {
                    x / width
                } else {
                    y / height
                },
            },
            Drag::Split(..) => return,
            Drag::End(end) => {
                // Measured on screen: the window moves while it's dragged.
                let Some(window) = app.frame() else { return };
                Event::MoveBarEnd {
                    end,
                    at: if edge.horizontal() {
                        window.x + x
                    } else {
                        window.y + y
                    },
                }
            }
            Drag::Thickness => {
                // Measured on screen: the window moves while it's dragged.
                let Some(window) = app.frame() else { return };
                let (sx, sy) = (window.x + x, window.y + y);
                Event::SetBarThickness(match edge {
                    Edge::Bottom => frame.bottom() - sy,
                    Edge::Top => sy - frame.y,
                    Edge::Left => sx - frame.x,
                    Edge::Right => frame.right() - sx,
                })
            }
        };
        self.core.handle(event, now);
    }
}

/// Whether `event` is the key for the letter `letter`, in either case.
fn is_key(event: &winit::event::KeyEvent, letter: &str) -> bool {
    matches!(
        event.logical_key.as_ref(),
        winit::keyboard::Key::Character(c) if c.eq_ignore_ascii_case(letter)
    )
}

impl ApplicationHandler for Shell {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if self.started {
            return;
        }
        self.started = true;
        self.scan_themes(Duration::ZERO);
        let (files, settings) = crate::preset_files::read();
        self.core.handle(
            Event::PresetFiles {
                files: &files,
                settings: settings.as_deref(),
            },
            Duration::ZERO,
        );
        self.save_presets();
        self.report_display(event_loop);
        // A first scene, so the Bar opens where it belongs.
        let now = self.now();
        self.core.decide(now);
        self.sync_windows(event_loop);
        self.report_display(event_loop);
        #[cfg(target_os = "macos")]
        if self.main_menu.is_none() {
            let wake = self.wake.clone();
            self.main_menu = Some(crate::main_menu::MainMenu::install(move || wake()));
            let mut maintenance = crate::maintenance::Maintenance::new(self.wake.clone());
            maintenance.at_launch(&mut self.core, now);
            self.maintenance = Some(maintenance);
        }
        #[cfg(windows)]
        if self.maintenance.is_none() {
            self.maintenance = Some(crate::maintenance::Maintenance::new(self.wake.clone()));
        }
    }

    fn exiting(&mut self, _event_loop: &ActiveEventLoop) {
        // A change still waiting for its auto-save pause is saved now.
        self.core.save_pending();
        self.save_presets();
        self.save_themes();
    }

    fn user_event(&mut self, _event_loop: &ActiveEventLoop, _wake: ()) {
        // Audio or a menu click arrived; about_to_wait feeds it in and decides.
    }

    fn window_event(&mut self, event_loop: &ActiveEventLoop, id: WindowId, event: WindowEvent) {
        let now = self.now();
        if let WindowEvent::ModifiersChanged(modifiers) = &event {
            self.modifiers = modifiers.state();
        }
        let moving = if cfg!(target_os = "macos") {
            self.modifiers.super_key()
        } else {
            self.modifiers.control_key()
        };
        // Letting go of Y ends arranging, if it was held rather than tapped;
        // letting go of ⌘ does too (`about_to_wait`).
        if matches!(&event, WindowEvent::KeyboardInput { event, .. }
            if event.state == ElementState::Released && is_key(event, "y"))
        {
            self.release_arrange_key(now);
        }
        let arranging = self.core.arranging();
        let Some(app) = self.windows.get_mut(&id) else {
            return;
        };
        let role = app.role;
        // The egui layer sees every event first; a click on it stays its own.
        let response = app.egui.on_window_event(&app.window, &event);
        // egui asks for a repaint after nearly every event, a redraw included;
        // only its own windows, or the Bar's button under the pointer, need one.
        let wants = match role {
            Role::Menu | Role::Settings | Role::Card => true,
            // The Bar's screen button shows while the pointer is over the Bar.
            Role::Meters(_) => {
                app.ui_hot
                    || app.ui.ctx.is_pointer_over_egui()
                    || matches!(
                        event,
                        WindowEvent::CursorEntered { .. } | WindowEvent::CursorLeft { .. }
                    )
            }
        };
        if response.repaint && wants && !matches!(event, WindowEvent::RedrawRequested) {
            app.window.request_redraw();
        }
        let on_ui = response.consumed;

        match event {
            WindowEvent::CloseRequested => match role {
                Role::Meters(WindowKey::Bar | WindowKey::Main) => event_loop.exit(),
                Role::Meters(WindowKey::PopOut(meter)) => {
                    self.core.handle(Event::DockBack { meter }, now)
                }
                Role::Menu => self.core.handle(Event::CloseMenu, now),
                Role::Settings => self.core.handle(Event::ShowSettings(false), now),
                Role::Card => {
                    let welcome = self
                        .core
                        .scene()
                        .is_some_and(|scene| scene.card == Some(dasmeter_core::Card::Welcome));
                    let close = if welcome {
                        Event::CloseWelcome
                    } else {
                        Event::CloseCard
                    };
                    self.core.handle(close, now);
                }
            },
            // Ctrl+Y, where there's no Window menu to give it (macOS has it there).
            WindowEvent::KeyboardInput { event: key, .. }
                if cfg!(not(target_os = "macos"))
                    && !on_ui
                    && key.state == ElementState::Pressed
                    && self.modifiers.control_key()
                    && is_key(&key, "y") =>
            {
                if let Some(on) = self.arrange_key.press(arranging, now) {
                    self.core.handle(Event::SetArranging(on), now);
                }
            }
            WindowEvent::KeyboardInput { event: key, .. }
                if arranging
                    && key.state == ElementState::Pressed
                    && key.logical_key
                        == winit::keyboard::Key::Named(winit::keyboard::NamedKey::Escape) =>
            {
                self.core.handle(Event::SetArranging(false), now);
            }
            // Ctrl+Z / Ctrl+Shift+Z where there's no menu bar to give them
            // (on macOS the Edit menu has them); a text field takes its own.
            WindowEvent::KeyboardInput { event: key, .. }
                if cfg!(not(target_os = "macos"))
                    && !on_ui
                    && key.state == ElementState::Pressed
                    && self.modifiers.control_key()
                    && is_key(&key, "z") =>
            {
                let redo = self.modifiers.shift_key();
                self.core
                    .handle(if redo { Event::Redo } else { Event::Undo }, now);
            }
            WindowEvent::Resized(size) => {
                app.surface
                    .resize(&mut app.painter.gpu, size.width, size.height);
                app.window.request_redraw();
                self.moved(id);
            }
            WindowEvent::Moved(_) => self.moved(id),
            WindowEvent::ScaleFactorChanged { .. } => {
                app.window.request_redraw();
                self.report_display(event_loop);
            }
            WindowEvent::Focused(true) => {
                app.had_focus = true;
                // Back in Das-Meter through a window that floats on top: its
                // normal ones come forward too, from behind other apps.
                #[cfg(target_os = "macos")]
                if matches!(role, Role::Meters(_)) && app.on_top == Some(true) {
                    crate::macos::order_front(
                        self.windows
                            .values()
                            .filter(|w| w.role != Role::Menu && w.on_top == Some(false))
                            .map(|w| &*w.window),
                    );
                }
                // The Bar or Window never hides its Pop-outs. A Pop-out comes
                // forward alone: raising the others would hide it.
                if matches!(role, Role::Meters(WindowKey::Bar | WindowKey::Main)) {
                    self.raise_pop_outs();
                }
            }
            // Clicking anywhere else closes the menu.
            WindowEvent::Focused(false) if role == Role::Menu && app.had_focus => {
                self.core.handle(Event::CloseMenu, now);
            }
            WindowEvent::ThemeChanged(theme) => {
                self.core
                    .handle(Event::SystemAppearance(appearance(theme)), now);
            }
            WindowEvent::Occluded(occluded) => {
                app.occluded = occluded;
                self.report_visible();
            }
            WindowEvent::CursorMoved { position, .. } => {
                let scale = app.window.scale_factor();
                let cursor = position.to_logical::<f32>(scale);
                let cursor = [cursor.x, cursor.y];
                app.cursor = Some(cursor);
                let Role::Meters(key) = role else { return };
                if let Some(drag) = app.drag {
                    self.dragged(drag, id, cursor);
                    return;
                }
                let point = app.fraction(cursor);
                let scene = self.core.scene();
                let handle = match (key, scene) {
                    (WindowKey::Bar | WindowKey::Main, Some(scene)) => {
                        self.handle_at(scene, &self.windows[&id], cursor)
                    }
                    _ => None,
                };
                let horizontal = scene
                    .and_then(|s| s.windows.iter().find(|w| w.key == WindowKey::Bar))
                    .and_then(|w| w.edge)
                    .is_none_or(Edge::horizontal);
                // A Meter being dragged crosses dividers without grabbing them.
                let holding = self.core.holds_meter();
                let handle = handle.filter(|_| !holding);
                let arranged = arranging && matches!(key, WindowKey::Bar | WindowKey::Main);
                let app = self.windows.get_mut(&id).expect("still open");
                app.handle = handle;
                // A divider moves along the Bar; the inner edge across it.
                let along = match handle {
                    Some(Drag::Divider(_) | Drag::End(_)) => Some(horizontal),
                    Some(Drag::Thickness) => Some(!horizontal),
                    Some(Drag::Split(_, direction)) => Some(direction == Direction::SideBySide),
                    Some(Drag::Move(_)) | None => None,
                };
                let icon = match along {
                    Some(true) => CursorIcon::ColResize,
                    Some(false) => CursorIcon::RowResize,
                    None if holding => CursorIcon::Grabbing,
                    None if arranged => CursorIcon::Grab,
                    None => CursorIcon::Default,
                };
                if icon != app.cursor_icon {
                    app.window.set_cursor(icon);
                    app.cursor_icon = icon;
                }
                self.core.handle(Event::Pointer(Some((key, point))), now);
            }
            WindowEvent::CursorLeft { .. } => {
                app.cursor = None;
                if matches!(role, Role::Meters(_)) {
                    self.core.handle(Event::Pointer(None), now);
                }
            }
            WindowEvent::MouseInput {
                state: ElementState::Released,
                button: MouseButton::Left,
                ..
            } => {
                // A divider drag ends; otherwise a box dragged over a Spectrum may.
                if app.drag.take().is_some() {
                    return;
                }
                let Role::Meters(window) = role else { return };
                let at = match app.cursor {
                    Some(cursor) => app.fraction(cursor),
                    // A Meter let go outside the window stays where it was.
                    None if self.core.holds_meter() => [-1.0, -1.0],
                    None => return,
                };
                self.core.handle(Event::Release { window, at }, now);
            }
            // A handle (the Bar's edge or a divider) or a ⌘-drag of the Bar
            // wins over whatever egui shows there.
            WindowEvent::MouseInput {
                state: ElementState::Pressed,
                button: MouseButton::Left,
                ..
            } if matches!(role, Role::Meters(_))
                && app.cursor.is_some()
                && (app.handle.is_some()
                    || (moving && !arranging && role == Role::Meters(WindowKey::Bar))) =>
            {
                app.drag = match (moving, app.cursor) {
                    (true, Some(cursor)) if !arranging && role == Role::Meters(WindowKey::Bar) => {
                        Some(Drag::Move(cursor))
                    }
                    _ => app.handle,
                };
            }
            WindowEvent::MouseInput {
                state: ElementState::Pressed,
                button,
                ..
            } if !on_ui => {
                let Role::Meters(window) = role else { return };
                let Some(cursor) = app.cursor else { return };
                let at = app.fraction(cursor);
                match button {
                    MouseButton::Left => self.core.handle(Event::Click { window, at }, now),
                    MouseButton::Right => self.core.handle(Event::OpenMenu { window, at }, now),
                    _ => {}
                }
            }
            // A .dasmeter-preset file dropped on a Bar, Pop-out or Window.
            WindowEvent::DroppedFile(path) if crate::sharing::is_preset(&path) => {
                crate::sharing::import(&mut self.core, &path, now);
            }
            // Audio files or folders: songs for a Tonal Balance Meter's Target,
            // or a file for a Quality Meter to check.
            WindowEvent::DroppedFile(path) => {
                if let Role::Meters(window) = role {
                    #[cfg(target_os = "macos")]
                    let cursor = crate::macos::pointer_in(&app.window);
                    #[cfg(windows)]
                    let cursor = crate::screens::pointer_in(&app.window);
                    #[cfg(not(any(target_os = "macos", windows)))]
                    let cursor = app.cursor;
                    let at = cursor.map(|cursor| app.fraction(cursor));
                    self.dropped.push((window, at, path));
                }
            }
            WindowEvent::RedrawRequested => self.draw(id),
            _ => {}
        }
    }

    fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
        let now = self.now();
        if self.arrange_key.is_down() && !self.command_held() {
            self.release_arrange_key(now);
        }
        #[cfg(target_os = "macos")]
        self.sync_launch_at_login(now);
        #[cfg(target_os = "macos")]
        if let Some(menu) = &mut self.main_menu {
            let commands = menu.commands();
            let clicked = !commands.is_empty();
            for command in commands {
                match command {
                    crate::main_menu::Command::Core(event) => self.core.handle(event, now),
                    crate::main_menu::Command::Undo => {
                        undo(&mut self.windows, &mut self.core, false, now);
                    }
                    crate::main_menu::Command::Redo => {
                        undo(&mut self.windows, &mut self.core, true, now);
                    }
                    crate::main_menu::Command::Export => crate::sharing::export(&self.core),
                    crate::main_menu::Command::Import => {
                        crate::sharing::import_chosen(&mut self.core, now);
                    }
                    crate::main_menu::Command::Open(url) => {
                        if let Some(app) = self.windows.values().next() {
                            app.ui.ctx.open_url(egui::OpenUrl::new_tab(url));
                            app.window.request_redraw();
                        }
                    }
                    crate::main_menu::Command::InstallSendPlugin => {
                        crate::maintenance::install_send_plugin();
                    }
                    crate::main_menu::Command::CheckForUpdates => {
                        if let Some(maintenance) = &mut self.maintenance {
                            maintenance.check_now(&mut self.core, now);
                        }
                    }
                    crate::main_menu::Command::Update => {
                        if let Some(maintenance) = &mut self.maintenance {
                            maintenance.update(open_in_browser);
                        }
                    }
                    crate::main_menu::Command::LaunchAtLogin(on) => {
                        self.core.handle(Event::SetLaunchAtLogin(on), now);
                    }
                    crate::main_menu::Command::Arrange => {
                        // As ⌘Y it can be held; clicked, it just switches.
                        let arranging = self.core.arranging();
                        let on = if self.modifiers.super_key() {
                            self.arrange_key.press(arranging, now)
                        } else {
                            Some(!arranging)
                        };
                        if let Some(on) = on {
                            self.core.handle(Event::SetArranging(on), now);
                        }
                    }
                    crate::main_menu::Command::ShowWindows => {
                        crate::macos::activate();
                        crate::macos::order_front(self.windows.values().map(|w| &*w.window));
                    }
                    crate::main_menu::Command::Uninstall => {
                        if crate::maintenance::uninstall() {
                            event_loop.exit();
                            return;
                        }
                    }
                }
            }
            // After the Presets are read at launch, so an opened file isn't overwritten.
            for path in self.opened_files.try_iter() {
                if crate::sharing::is_preset(&path) {
                    crate::sharing::import(&mut self.core, &path, now);
                }
            }
            if let Some(maintenance) = &mut self.maintenance {
                if maintenance.poll(&mut self.core, now) {
                    event_loop.exit();
                    return;
                }
                maintenance.check_if_due(&mut self.core, now);
                let version = maintenance.available().map(|r| r.version.to_string());
                menu.show_update(version.as_deref());
            }
            let float_on_top = match self.core.mode() {
                dasmeter_core::LayoutMode::Bar => {
                    self.core.layout().screen == dasmeter_core::ScreenMode::FloatOnTop
                }
                dasmeter_core::LayoutMode::Window => self.core.window_layout().on_top,
            };
            menu.show_toggles(self.core.show_in_dock(), self.core.launch_at_login());
            menu.show(
                self.core.listen_to(),
                self.core.mode(),
                float_on_top,
                self.core.arranging(),
                clicked,
            );
            if let Some(scene) = self.core.scene() {
                menu.show_presets(&scene.presets, clicked);
                menu.show_missing_displays(&scene.missing_displays);
            }
        }
        // After the Presets are read at launch, so an opened file isn't overwritten.
        #[cfg(not(target_os = "macos"))]
        if self.started {
            for path in self.opened_files.try_iter() {
                crate::sharing::import(&mut self.core, &path, now);
            }
        }
        #[cfg(windows)]
        if let Some(maintenance) = &mut self.maintenance {
            if maintenance.poll(&mut self.core, now) {
                event_loop.exit();
                return;
            }
            maintenance.check_if_due(&mut self.core, now);
            let offer = crate::ui::UpdateOffer {
                available: maintenance.available().map(|r| r.version.to_string()),
                busy: maintenance.busy(),
            };
            for app in self.windows.values() {
                crate::ui::set_update_offer(&app.ui.ctx, offer.clone());
            }
        }
        self.pump_audio_files(now);
        self.save_themes();
        self.save_presets();
        if now >= self.theme_scan_at {
            self.scan_themes(now);
            // Displays plugged in or out, or rearranged, since the last look.
            self.report_display(event_loop);
        }
        let pump_at = self.pump(now);
        // A/B waveforms read in the background.
        let read: Vec<_> = self.overviews.1.try_iter().collect();
        for (file, overview) in &read {
            self.core.handle(Event::AbOverview { file, overview }, now);
        }
        // B's song as played, for Spectrums showing it (the first B playing).
        if let Some(player) = self.players.values_mut().next() {
            player.take_monitor(&mut self.b_frames);
            if !self.b_frames.is_empty() {
                self.core.handle(
                    Event::BAudio {
                        frames: &self.b_frames,
                        sample_rate: player.rate(),
                    },
                    now,
                );
            }
        }
        let decision = self.core.decide(now);
        if let Some(audio) = &self.audio {
            let pace = if !self.core.visible() {
                crate::capture::HIDDEN
            } else if decision == (Decision::Sleep { until: None }) && self.core.settled() {
                crate::capture::SETTLED
            } else {
                crate::capture::DRAWING
            };
            audio.pace.store(pace, Ordering::Release);
        }
        let wake_at = match decision {
            Decision::Draw => {
                self.sync_windows(event_loop);
                self.sync_ab();
                None
            }
            Decision::Sleep { until } => {
                // In step with the display: the last frame again on this
                // refresh (cheap: unchanged Meters keep their shapes), so the
                // next new one lands on its own refresh.
                if self.core.keeps_presenting(now) {
                    for app in self.windows.values() {
                        if matches!(app.role, Role::Meters(_)) {
                            app.window.request_redraw();
                        }
                    }
                }
                until
            }
        };
        if self.ui_wake.is_some_and(|at| at <= now) {
            self.ui_wake = None;
            for app in self.windows.values() {
                app.window.request_redraw();
            }
        }
        let wake_at = [wake_at, pump_at, self.ui_wake, Some(self.theme_scan_at)]
            .into_iter()
            .flatten()
            .min();
        match wake_at {
            Some(at) => event_loop.set_control_flow(ControlFlow::WaitUntil(self.start + at)),
            None => event_loop.set_control_flow(ControlFlow::Wait),
        }
    }
}

#[cfg(target_os = "macos")]
/// ⌘Z (or ⇧⌘Z, `redo`): to the text field being typed in, if there's
/// one, else Undo (Redo) of the last change.
fn undo(windows: &mut HashMap<WindowId, AppWindow>, core: &mut AppCore, redo: bool, now: Duration) {
    let typing = windows
        .values_mut()
        .find(|app| app.window.has_focus() && app.ui.ctx.egui_wants_keyboard_input());
    if let Some(app) = typing {
        let modifiers = if redo {
            egui::Modifiers::COMMAND | egui::Modifiers::SHIFT
        } else {
            egui::Modifiers::COMMAND
        };
        app.keys.push(egui::Event::Key {
            key: egui::Key::Z,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers,
        });
        app.window.request_redraw();
        return;
    }
    core.handle(if redo { Event::Redo } else { Event::Undo }, now);
}

impl Shell {
    /// Songs from files (or folders) for a Tonal Balance Meter's Target: its
    /// Target, or a new one named after their folder.
    fn add_target_files(&mut self, meter: usize, paths: Vec<std::path::PathBuf>, now: Duration) {
        let target = self
            .core
            .scene()
            .and_then(|scene| {
                scene
                    .windows
                    .iter()
                    .flat_map(|w| &w.meters)
                    .find(|m| m.meter == meter)
            })
            .and_then(|m| m.tonal_balance.as_ref())
            .and_then(|t| t.target.as_ref())
            .map(|t| t.name.clone())
            .unwrap_or_else(|| dasmeter_core::targets::SONGS.to_owned());
        let files = crate::audio_files::audio_files_in(&paths);
        if files.is_empty() {
            return;
        }
        self.analyse_files(
            meter,
            crate::audio_files::Purpose::Target(target),
            files,
            now,
        );
    }

    /// Whether ⌘ (Ctrl elsewhere) is down right now. Asked of the system
    /// where it can be: winit calls it let go whenever a window loses focus,
    /// as on the click that picks up a Meter in another one.
    fn command_held(&self) -> bool {
        #[cfg(target_os = "macos")]
        return crate::macos::command_held();
        #[cfg(windows)]
        return crate::screens::control_held();
        #[cfg(not(any(target_os = "macos", windows)))]
        return self.modifiers.control_key();
    }

    /// ⌘Y was let go: that ends arranging, if it was held rather than tapped.
    fn release_arrange_key(&mut self, now: Duration) {
        if let Some(on) = self.arrange_key.release(now) {
            self.core.handle(Event::SetArranging(on), now);
        }
    }

    /// Hands a file to the background thread to check for a Quality Meter.
    fn check_file(&mut self, meter: usize, file: std::path::PathBuf, now: Duration) {
        let check = dasmeter_core::FileCheck {
            name: crate::audio_files::file_name(&file),
            path: file.clone(),
            state: dasmeter_core::FileCheckState::Reading,
        };
        self.core.handle(
            Event::CheckFile {
                meter,
                check: Some(&check),
            },
            now,
        );
        let wake = self.wake.clone();
        self.audio_files
            .get_or_insert_with(|| crate::audio_files::Uploads::start(wake))
            .check(meter, file);
    }

    /// Hands files to the background thread for a Tonal Balance Meter.
    fn analyse_files(
        &mut self,
        meter: usize,
        purpose: crate::audio_files::Purpose,
        files: Vec<std::path::PathBuf>,
        now: Duration,
    ) {
        let Some(dasmeter_core::MeterSettings::TonalBalance(settings)) =
            self.core.meter_settings(meter)
        else {
            return;
        };
        let progress = self.upload_progress.entry(meter).or_default();
        progress.total += files.len();
        let progress = progress.clone();
        self.core.handle(
            Event::UploadProgress {
                meter,
                progress: Some(&progress),
            },
            now,
        );
        let wake = self.wake.clone();
        self.audio_files
            .get_or_insert_with(|| crate::audio_files::Uploads::start(wake))
            .add(crate::audio_files::Job {
                meter,
                purpose,
                files,
                mono_cutoff: settings.mono_cutoff,
                parts: settings.parts,
            });
    }

    /// Files dropped on a Tonal Balance Meter go to its Target, one dropped
    /// on a Quality Meter is checked; what the background thread finished
    /// goes to the core.
    fn pump_audio_files(&mut self, now: Duration) {
        use crate::audio_files::{Purpose, Report};
        let dropped = std::mem::take(&mut self.dropped);
        let mut batches: Vec<(usize, Vec<std::path::PathBuf>)> = Vec::new();
        for (window, at, path) in dropped {
            use dasmeter_core::MeterSettings::{Quality, TonalBalance};
            let takes_files = |meter: &usize| {
                matches!(
                    self.core.meter_settings(*meter),
                    Some(TonalBalance(_) | Quality(_))
                )
            };
            let under = at
                .and_then(|at| self.core.meter_at(window, at))
                .filter(takes_files);
            // Else the window's only Tonal Balance Meter, or its only Quality
            // Meter, if there's one.
            let only = |wanted: fn(&dasmeter_core::MeterSettings) -> bool| {
                let scene = self.core.scene()?;
                let window = scene.windows.iter().find(|w| w.key == window)?;
                let mut meters =
                    window.meters.iter().map(|m| m.meter).filter(|&meter| {
                        self.core.meter_settings(meter).is_some_and(|s| wanted(&s))
                    });
                let first = meters.next()?;
                meters.next().is_none().then_some(first)
            };
            let meter = under
                .or_else(|| only(|s| matches!(s, TonalBalance(_))))
                .or_else(|| only(|s| matches!(s, Quality(_))));
            let Some(meter) = meter else { continue };
            match batches.iter_mut().find(|(m, _)| *m == meter) {
                Some((_, paths)) => paths.push(path),
                None => batches.push((meter, vec![path])),
            }
        }
        for (meter, paths) in batches {
            if let Some(dasmeter_core::MeterSettings::Quality(_)) = self.core.meter_settings(meter)
            {
                // One at a time: the first of them.
                let file = crate::audio_files::audio_files_in(&paths)
                    .into_iter()
                    .next();
                // What isn't an audio file by its name is tried too, and says so.
                if let Some(file) = file.or_else(|| paths.into_iter().find(|p| p.is_file())) {
                    self.check_file(meter, file, now);
                }
            } else {
                self.add_target_files(meter, paths, now);
            }
        }
        let Some(files) = &self.audio_files else {
            return;
        };
        let reports: Vec<Report> = files.reports().collect();
        for report in reports {
            match report {
                Report::Checked { meter, check } => self.core.handle(
                    Event::CheckFile {
                        meter,
                        check: Some(&check),
                    },
                    now,
                ),
                Report::File {
                    meter,
                    purpose,
                    parts,
                    name,
                    path,
                    result,
                } => {
                    match (purpose, result) {
                        (Purpose::Target(target), Ok(summary)) => {
                            let song = dasmeter_core::TargetSong::new(&name, parts, &summary)
                                .with_file(&path.to_string_lossy());
                            self.core.handle(
                                Event::AddTargetSongs {
                                    meter,
                                    target: &target,
                                    songs: &[song],
                                },
                                now,
                            );
                        }
                        (Purpose::Compare, Ok(summary)) => {
                            self.core.handle(
                                Event::CompareFile {
                                    meter,
                                    file: Some((&name, &*summary)),
                                },
                                now,
                            );
                        }
                        (_, Err(reason)) => {
                            let progress = self.upload_progress.entry(meter).or_default();
                            progress.failed.push((name, reason));
                        }
                    }
                    let progress = self.upload_progress.entry(meter).or_default();
                    progress.done += 1;
                    let progress = progress.clone();
                    self.core.handle(
                        Event::UploadProgress {
                            meter,
                            progress: Some(&progress),
                        },
                        now,
                    );
                }
                Report::Done { meter } => {
                    // Over once every batch is done; failures stay until dismissed.
                    let Some(progress) = self.upload_progress.get(&meter) else {
                        continue;
                    };
                    if progress.done >= progress.total && progress.failed.is_empty() {
                        self.upload_progress.remove(&meter);
                        self.core.handle(
                            Event::UploadProgress {
                                meter,
                                progress: None,
                            },
                            now,
                        );
                    }
                }
            }
        }
    }

    /// A Pop-out moved or was resized: by the user if it isn't where the
    /// scene last put it.
    fn moved(&mut self, id: WindowId) {
        let Some(app) = self.windows.get(&id) else {
            return;
        };
        let Some(frame) = app.frame() else { return };
        if app
            .reported
            .or(app.placed)
            .is_some_and(|known| close(known, frame))
        {
            return;
        }
        let event = match app.role {
            Role::Meters(WindowKey::PopOut(meter)) => Event::PopOutMoved { meter, frame },
            Role::Meters(WindowKey::Main) => Event::WindowMoved(frame),
            _ => return,
        };
        if let Some(app) = self.windows.get_mut(&id) {
            app.reported = Some(frame);
        }
        let now = self.now();
        self.core.handle(event, now);
    }
}

/// Hidden, for finding stutter: with `DASMETER_FRAME_LOG=<file>`, one line a
/// frame: when drawing began, when its frame was ready to draw into (it
/// waits for the display) and when it was presented (ms since launch), and
/// the first Waveform's newest column and lag.
struct FrameLog(std::io::BufWriter<std::fs::File>);

impl FrameLog {
    fn open() -> Option<FrameLog> {
        let path = std::env::var_os("DASMETER_FRAME_LOG")?;
        let file = std::fs::File::create(path).ok()?;
        Some(FrameLog(std::io::BufWriter::new(file)))
    }

    fn frame(
        &mut self,
        began: Duration,
        acquired: Duration,
        presented: Duration,
        scene: Option<&dasmeter_core::Scene>,
    ) {
        use std::io::Write;
        let waveform = scene.and_then(|scene| {
            scene
                .windows
                .iter()
                .flat_map(|w| &w.meters)
                .find_map(|m| match &m.state {
                    dasmeter_core::MeterState::Live(dasmeter_core::MeterView::Waveform {
                        completed,
                        lag,
                        ..
                    }) => Some((*completed, *lag)),
                    _ => None,
                })
        });
        let ms = |d: Duration| d.as_secs_f64() * 1000.0;
        let (completed, lag) = waveform.unwrap_or((0, 0.0));
        let _ = writeln!(
            self.0,
            "{:.3} {:.3} {:.3} {completed} {lag:.2}",
            ms(began),
            ms(acquired),
            ms(presented)
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// One display at 150 %: 1280×800 logical, the taskbar's 48 below the
    /// usable 752 (the Windows hand test of #123).
    const USABLE: Rect = Rect {
        x: 0.0,
        y: 0.0,
        width: 1280.0,
        height: 752.0,
    };

    #[test]
    fn a_menu_near_the_bottom_opens_above_the_click() {
        let [x, y] = fit_menu([368.0, 727.0], [300.0, 640.0], USABLE);
        assert_eq!(x, 368.0);
        assert_eq!(y, 87.0);
        assert!(y + 640.0 <= USABLE.bottom());
    }

    #[test]
    fn a_menu_taller_than_the_room_above_and_below_is_moved_in() {
        // Near the left edge, half-way down: neither below nor above fits.
        let [x, y] = fit_menu([14.0, 368.0], [300.0, 640.0], USABLE);
        assert_eq!(x, 14.0);
        assert!(y >= 0.0 && y + 640.0 <= USABLE.bottom(), "y {y}");
    }

    #[test]
    fn a_menu_near_the_right_edge_opens_left_of_the_click() {
        let [x, _] = fit_menu([1200.0, 100.0], [300.0, 400.0], USABLE);
        assert_eq!(x, 900.0);
    }

    #[test]
    fn the_settings_window_fits_above_the_taskbar() {
        let (at, [width, height]) = settings_frame(USABLE);
        assert_eq!(width, SETTINGS_SIZE.0);
        let bottom = at[1] + height + FRAME_ALLOWANCE[1];
        assert!(
            bottom <= USABLE.bottom() - SCREEN_MARGIN + 0.01,
            "bottom {bottom}"
        );
        assert!(at[1] >= SCREEN_MARGIN - 0.01);
        // A large display keeps the asked-for size.
        let big = Rect {
            width: 2560.0,
            height: 1400.0,
            ..USABLE
        };
        assert_eq!(settings_frame(big).1, [SETTINGS_SIZE.0, SETTINGS_SIZE.1]);
    }
}
