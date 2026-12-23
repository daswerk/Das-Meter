//! Presets with files in memory and a fake clock: first launch, auto-save,
//! Revert, versions, built-ins, managing, shortcuts and Send Plugin matching.

use std::collections::BTreeMap;
use std::time::Duration;

use dasmeter_core::{
    AUTOSAVE_DELAY, AppCore, Edge, Event, LayoutMode, ListenTo, MeterKind, MeterState, PresetData,
    PresetFile, PresetOp, Scene, SendPlugin, SendPluginState, WindowKey,
};

/// The presets folder, `settings.toml`, the trash and the Preset files' `.bak`s.
#[derive(Default, Clone)]
struct Disk {
    files: BTreeMap<String, String>,
    settings: Option<String>,
    trash: Vec<String>,
}

impl Disk {
    fn apply(&mut self, ops: Vec<PresetOp>) {
        for op in ops {
            match op {
                PresetOp::Write {
                    file_name,
                    contents,
                } => {
                    self.files.insert(file_name, contents);
                }
                PresetOp::WriteIfMissing {
                    file_name,
                    contents,
                } => {
                    self.files.entry(file_name).or_insert(contents);
                }
                PresetOp::Trash { file_name } => {
                    self.files.remove(&file_name);
                    self.trash.push(file_name);
                }
                PresetOp::Settings { contents } => self.settings = Some(contents),
            }
        }
    }

    fn preset_files(&self) -> Vec<PresetFile> {
        self.files
            .iter()
            .filter(|(name, _)| name.ends_with(".toml"))
            .map(|(name, text)| PresetFile {
                file_name: name.clone(),
                text: text.clone(),
            })
            .collect()
    }
}

struct App {
    core: AppCore,
    now: Duration,
    disk: Disk,
}

impl App {
    /// Launches the app on `disk`.
    fn launch(disk: Disk) -> App {
        let mut app = App {
            core: AppCore::new(),
            now: Duration::ZERO,
            disk,
        };
        let files = app.disk.preset_files();
        let settings = app.disk.settings.clone();
        app.send(Event::PresetFiles {
            files: &files,
            settings: settings.as_deref(),
        });
        app.flush();
        app
    }

    fn first_launch() -> App {
        App::launch(Disk::default())
    }

    /// Quits (after the pending save) and launches again on the same disk.
    fn relaunch(mut self) -> App {
        self.wait(AUTOSAVE_DELAY * 2);
        App::launch(self.disk)
    }

    fn send(&mut self, event: Event) {
        self.core.handle(event, self.now);
    }

    fn flush(&mut self) {
        let ops = self.core.take_preset_ops();
        self.disk.apply(ops);
    }

    /// Lets time pass, drawing as the shell would, and writes what the core asks.
    fn wait(&mut self, time: Duration) {
        let end = self.now + time;
        while self.now < end {
            self.now += Duration::from_millis(100);
            self.core.decide(self.now);
            self.flush();
        }
    }

    fn scene(&mut self) -> Scene {
        self.now += Duration::from_millis(40);
        self.core.decide(self.now);
        self.flush();
        self.core.scene().unwrap().clone()
    }

    fn names(&mut self) -> Vec<String> {
        self.scene()
            .presets
            .list
            .iter()
            .map(|p| p.name.clone())
            .collect()
    }

    fn current(&mut self) -> String {
        let scene = self.scene();
        let i = scene.presets.current.expect("a Preset is open");
        scene.presets.list[i].name.clone()
    }

    fn edge(&mut self) -> Option<Edge> {
        self.scene().windows[0].edge
    }
}

#[test]
fn first_launch_copies_the_built_ins_and_opens_the_top_bar() {
    let mut app = App::first_launch();
    assert_eq!(app.names(), BUILT_INS);
    assert_eq!(app.current(), TOP_BAR);
    assert_eq!(app.scene().mode, LayoutMode::Bar);
    assert_eq!(app.edge(), Some(Edge::Top));
    assert!(app.scene().presets.list.iter().all(|p| p.built_in));
    let files: Vec<&String> = app.disk.files.keys().collect();
    assert_eq!(files, [MASTERING_FILE, MIXING_FILE, TOP_BAR_FILE]);
    assert!(app.disk.settings.is_some());
}

/// The built-ins, in their first-launch order.
const BUILT_INS: [&str; 3] = [TOP_BAR, MIXING, MASTERING];
const TOP_BAR: &str = "Producing Top-Bar 1.0";
const MIXING: &str = "Mixing/Producing 1.0";
const MASTERING: &str = "Mastering 1.0";
const TOP_BAR_FILE: &str = "producing-top-bar-1.0.toml";
const MIXING_FILE: &str = "mixing-producing-1.0.toml";
const MASTERING_FILE: &str = "mastering-1.0.toml";

impl App {
    /// The kinds of the Meters the open Preset shows, in Meter order.
    fn shown(&mut self) -> Vec<MeterKind> {
        let scene = self.scene();
        let mut meters: Vec<_> = scene.windows.iter().flat_map(|w| &w.meters).collect();
        meters.sort_by_key(|m| m.meter);
        meters.iter().map(|m| m.settings.kind()).collect()
    }

    fn switch_to(&mut self, name: &str) {
        let index = self.names().iter().position(|n| n == name).unwrap();
        self.send(Event::SwitchPreset { index });
    }
}

#[test]
fn the_built_ins_hold_the_meters_for_their_job_in_their_own_theme() {
    use MeterKind::*;
    let mut app = App::first_launch();
    assert_eq!(
        app.shown(),
        [Waveform, Spectrogram, Stereometer, Spectrum, Loudness]
    );
    assert_eq!(app.scene().theme.name, TOP_BAR);
    app.switch_to(MIXING);
    assert_eq!(app.scene().mode, LayoutMode::Window);
    assert_eq!(
        app.shown(),
        [
            Spectrum,
            Stereometer,
            Loudness,
            Waveform,
            StereoBands,
            TonalBalance
        ]
    );
    assert_eq!(app.scene().theme.name, MIXING);
    app.switch_to(MASTERING);
    assert_eq!(app.scene().mode, LayoutMode::Window);
    assert_eq!(
        app.shown(),
        [
            StereoBands,
            Goniometer,
            Loudness,
            Spectrum,
            Waveform,
            TonalBalance
        ]
    );
    assert_eq!(app.scene().theme.name, MASTERING);
    // No Send Plugin of whoever made them is waited for.
    app.send(Event::SetListenTo(ListenTo::SendPlugins));
    let scene = app.scene();
    assert!(
        scene
            .windows
            .iter()
            .flat_map(|w| &w.meters)
            .all(|m| !matches!(m.state, MeterState::WaitingFor(_))),
        "the built-ins pick no Send Plugins"
    );
}

#[test]
fn an_older_install_gets_the_new_built_ins_once_and_keeps_its_own() {
    // Copied by a version with other built-ins, which this one doesn't have.
    let mut disk = Disk::default();
    for (file, name, built_in) in [
        ("bar.toml", "Bar", "bar"),
        ("mixing.toml", "Mixing", "mixing"),
        ("mastering.toml", "Mastering", "mastering"),
    ] {
        let data = PresetData {
            name: name.to_owned(),
            ..PresetData::default()
        };
        let text = format!("built_in = \"{built_in}\"\n{}", data.to_toml());
        disk.files.insert(file.to_owned(), text);
    }
    disk.settings = Some(
        "order = [\"bar.toml\", \"mixing.toml\", \"mastering.toml\"]\n\
         [first_launch]\nbuilt_ins_copied = true\nbuilt_ins_version = 2\n"
            .to_owned(),
    );
    let mut app = App::launch(disk);
    assert_eq!(
        app.names(),
        ["Bar", "Mixing", "Mastering", TOP_BAR, MIXING, MASTERING],
        "the built-ins come after its own"
    );
    let list = app.scene().presets.list;
    assert!(
        list[..3].iter().all(|p| !p.built_in && !p.broken),
        "the earlier built-ins' copies read as its own Presets"
    );
    assert!(list[3..].iter().all(|p| p.built_in));

    // Deleted after: not copied again.
    let index = app.names().iter().position(|n| n == MASTERING).unwrap();
    app.send(Event::DeletePreset { index });
    app.flush();
    let mut app = app.relaunch();
    assert_eq!(app.names(), ["Bar", "Mixing", "Mastering", TOP_BAR, MIXING]);
}

#[test]
fn a_deleted_built_in_isnt_copied_again() {
    let mut app = App::first_launch();
    app.send(Event::DeletePreset { index: 2 });
    app.flush();
    let mut app = app.relaunch();
    let mut left = BUILT_INS.to_vec();
    left.remove(2);
    assert_eq!(app.names(), left);
}

/// A Preset of one's own to change: the built-ins copy themselves instead.
fn with_own_preset() -> App {
    let mut app = App::first_launch();
    app.send(Event::SavePresetAsNew);
    app.flush();
    app
}
const OWN_FILE: &str = "producing-top-bar-1-0-2.toml";

#[test]
fn changes_are_saved_after_a_pause_and_come_back_at_launch() {
    let mut app = with_own_preset();
    let before = app.disk.files[OWN_FILE].clone();
    app.send(Event::SetEdge(Edge::Left));
    app.wait(AUTOSAVE_DELAY / 2);
    assert_eq!(app.disk.files[OWN_FILE], before, "not before the pause");
    // Another change restarts the pause.
    app.send(Event::SetBarThickness(240.0));
    app.wait(AUTOSAVE_DELAY / 2 + Duration::from_millis(200));
    assert_eq!(app.disk.files[OWN_FILE], before);
    app.wait(AUTOSAVE_DELAY);
    assert_ne!(app.disk.files[OWN_FILE], before, "saved after the pause");
    assert_eq!(app.names().len(), 4, "in place, not as another copy");

    // Everything comes back as it was: the last Preset, its layout and Meters.
    let mut app = app.relaunch();
    assert_eq!(app.current(), format!("{TOP_BAR} (2)"));
    assert_eq!(app.edge(), Some(Edge::Left));
    assert_eq!(app.core.layout().thickness, 240.0);
}

#[test]
fn changing_a_built_in_makes_a_new_preset() {
    let mut app = App::first_launch();
    let before = app.disk.files.clone();
    app.send(Event::SwitchPreset { index: 1 });
    app.send(Event::ClosePane { meter: 2 });
    app.wait(AUTOSAVE_DELAY * 2);
    let copy = format!("{MIXING} copy");
    // Last in the list, so the others keep their shortcuts, and in use.
    assert_eq!(app.names(), [TOP_BAR, MIXING, MASTERING, &copy]);
    assert_eq!(app.current(), copy);
    assert!(!app.scene().presets.list[3].built_in);
    for (file, text) in &before {
        assert_eq!(&app.disk.files[file], text, "{file} is as it came");
    }
    // Further changes go into the copy.
    app.send(Event::ClosePane { meter: 3 });
    let mut app = app.relaunch();
    assert_eq!(app.names().len(), 4);
    assert_eq!(app.current(), copy);
    assert_eq!(app.scene().windows[0].meters.len(), 4);
    app.send(Event::SwitchPreset { index: 1 });
    assert_eq!(app.scene().windows[0].meters.len(), 6);
    // Changed again: another one.
    app.send(Event::ClosePane { meter: 2 });
    app.wait(AUTOSAVE_DELAY * 2);
    assert_eq!(app.current(), format!("{copy} (2)"));
}

#[test]
fn changing_a_built_ins_theme_makes_a_new_preset() {
    let mut app = App::first_launch();
    let themes = app.scene().theme.themes;
    let dark = themes.iter().position(|t| t.name == "Dark").unwrap();
    app.send(Event::ChooseTheme { light: dark, dark });
    app.wait(AUTOSAVE_DELAY * 2);
    assert_eq!(app.current(), format!("{TOP_BAR} copy"));
    app.send(Event::SwitchPreset { index: 0 });
    assert_eq!(app.scene().theme.name, TOP_BAR);
}

#[test]
fn a_change_before_switching_away_is_kept_in_a_copy() {
    let mut app = App::first_launch();
    app.send(Event::SetEdge(Edge::Left));
    app.send(Event::PresetShortcut { number: 2 });
    assert_eq!(app.current(), MIXING, "the shortcut means the same Preset");
    app.send(Event::SwitchPreset { index: 3 });
    assert_eq!(app.edge(), Some(Edge::Left));
}

#[test]
fn opening_a_built_in_and_moving_its_window_makes_no_copy() {
    let mut app = App::first_launch();
    let frame = dasmeter_core::Rect {
        x: 10.0,
        y: 50.0,
        width: 900.0,
        height: 600.0,
    };
    for index in 0..3 {
        app.send(Event::SwitchPreset { index });
        app.send(Event::WindowMoved(frame));
        // Changed and changed back is no change either.
        app.send(Event::ShowOverFullscreen(true));
        app.send(Event::ShowOverFullscreen(false));
        app.wait(AUTOSAVE_DELAY * 2);
    }
    assert_eq!(app.names(), BUILT_INS);
    // Where the window was put is kept.
    let mut app = app.relaunch();
    assert_eq!(app.current(), MASTERING);
    assert_eq!(app.scene().windows[0].frame, Some(frame));
}

#[test]
fn a_built_ins_pending_change_leaves_no_copy_where_it_isnt_wanted() {
    // Reverted before it was saved.
    let mut app = App::first_launch();
    app.send(Event::SetEdge(Edge::Left));
    app.send(Event::RevertPreset);
    app.wait(AUTOSAVE_DELAY * 2);
    assert_eq!(app.names(), BUILT_INS);
    assert_eq!(app.edge(), Some(Edge::Top));
    // Saved as new: that's the one copy.
    app.send(Event::SetEdge(Edge::Left));
    app.send(Event::SavePresetAsNew);
    app.wait(AUTOSAVE_DELAY * 2);
    assert_eq!(app.names().len(), 4);
    assert_eq!(app.edge(), Some(Edge::Left));
    // Renamed: the name is the copy's.
    app.send(Event::SwitchPreset { index: 0 });
    app.send(Event::SetEdge(Edge::Right));
    app.send(Event::RenamePreset {
        index: 0,
        name: "Mine",
    });
    assert_eq!(app.current(), "Mine");
    assert_eq!(app.names()[0], TOP_BAR);
}

#[test]
fn the_built_ins_dont_open_on_top() {
    let mut app = App::first_launch();
    for index in 0..3 {
        app.send(Event::SwitchPreset { index });
        assert!(app.scene().windows.iter().all(|w| !w.on_top));
        app.send(Event::SetMode(LayoutMode::Bar));
        assert!(app.scene().windows.iter().all(|w| !w.on_top));
        app.send(Event::RevertPreset);
    }
}

#[test]
fn app_settings_live_in_settings_toml() {
    let mut app = App::first_launch();
    let mut settings = app.core.app_settings();
    settings.check_for_updates = false;
    app.send(Event::SetApp(settings));
    app.flush();
    assert!(
        app.disk
            .settings
            .as_ref()
            .unwrap()
            .contains("check_for_updates = false")
    );
    let app = app.relaunch();
    assert!(!app.core.app_settings().check_for_updates);
}

#[test]
fn revert_goes_back_to_the_preset_as_opened() {
    let mut app = with_own_preset();
    assert!(!app.scene().presets.can_revert);
    app.send(Event::SetEdge(Edge::Left));
    app.wait(AUTOSAVE_DELAY * 2);
    assert!(app.scene().presets.can_revert);
    app.send(Event::RevertPreset);
    assert_eq!(app.edge(), Some(Edge::Top));
    app.wait(AUTOSAVE_DELAY * 2);
    assert!(!app.scene().presets.can_revert);
    let saved: PresetData = toml::from_str(&app.disk.files[OWN_FILE]).unwrap();
    assert_eq!(saved.bar.edge, Edge::Top, "the reverted state is saved");

    // Revert only goes back to the last switch.
    app.send(Event::SetEdge(Edge::Bottom));
    app.send(Event::SwitchPreset { index: 0 });
    app.send(Event::SwitchPreset { index: 1 });
    app.send(Event::RevertPreset);
    assert_eq!(app.edge(), Some(Edge::Bottom));
}

#[test]
fn an_older_file_is_migrated_with_a_one_time_backup() {
    let mut disk = App::first_launch().disk;
    // Version 0: no `version`, and the mode was called `layout`.
    let old = "name = \"Old\"\nlayout = \"window\"\n";
    disk.files.insert("old.toml".into(), old.into());
    let mut app = App::launch(disk);
    assert!(app.names().contains(&"Old".to_owned()));
    assert_eq!(app.disk.files["old.toml.bak"], old);
    let migrated: PresetData = toml::from_str(&app.disk.files["old.toml"]).unwrap();
    assert_eq!(migrated.version, 1);
    assert_eq!(migrated.mode, LayoutMode::Window);

    // The backup is written once: a later migration never replaces it.
    app.disk
        .files
        .insert("old.toml".into(), "name = \"Old\"\n".into());
    let app = App::launch(app.disk);
    assert_eq!(app.disk.files["old.toml.bak"], old);
}

#[test]
fn a_newer_file_is_read_only_and_never_saved_over() {
    let mut disk = App::first_launch().disk;
    let newer = "version = 9\nname = \"Future\"\nmode = \"Window\"\nhologram = true\n";
    disk.files.insert("future.toml".into(), newer.into());
    let mut app = App::launch(disk);
    let index = app
        .names()
        .iter()
        .position(|n| n == "Future (newer, read-only)")
        .unwrap();
    app.send(Event::SwitchPreset { index });
    assert_eq!(
        app.scene().mode,
        LayoutMode::Window,
        "what's understood loads"
    );
    app.send(Event::ClosePane { meter: 0 });
    app.wait(AUTOSAVE_DELAY * 2);
    assert_eq!(app.disk.files["future.toml"], newer);
    app.send(Event::RenamePreset {
        index,
        name: "Mine",
    });
    app.flush();
    assert_eq!(app.disk.files["future.toml"], newer);
}

#[test]
fn a_broken_file_is_listed_but_never_opened_or_deleted() {
    let mut disk = App::first_launch().disk;
    disk.files.insert("zz.toml".into(), "name = [".into());
    let mut app = App::launch(disk);
    let names = app.names();
    let index = names
        .iter()
        .position(|n| n == "zz.toml (can't be read)")
        .unwrap();
    assert!(app.scene().presets.list[index].broken);
    app.send(Event::SwitchPreset { index });
    assert_eq!(app.current(), TOP_BAR);
    app.send(Event::DeletePreset { index });
    app.flush();
    assert!(app.disk.files.contains_key("zz.toml"));
    assert!(app.disk.trash.is_empty());
}

#[test]
fn reset_brings_a_built_in_back() {
    // Earlier versions saved changes into the built-in itself.
    let mut disk = App::first_launch().disk;
    let mut edited = PresetData::built_in(dasmeter_core::BuiltIn::MixingProducing1);
    assert!(edited.window.close_pane(1));
    edited.name = "My mix".to_owned();
    disk.files.insert(MIXING_FILE.to_owned(), edited.to_toml());
    let mut app = App::launch(disk);
    app.send(Event::SwitchPreset { index: 1 });
    assert_eq!(app.current(), "My mix");
    assert_eq!(app.scene().windows[0].meters.len(), 5);
    app.send(Event::ResetPreset { index: 1 });
    app.flush();
    assert_eq!(app.current(), MIXING);
    assert_eq!(app.scene().windows[0].meters.len(), 6);
    let saved: PresetData = toml::from_str(&app.disk.files[MIXING_FILE]).unwrap();
    assert_eq!(
        saved,
        PresetData::built_in(dasmeter_core::BuiltIn::MixingProducing1)
    );
}

#[test]
fn deleting_the_current_preset_switches_to_the_one_above() {
    let mut app = App::first_launch();
    app.send(Event::SwitchPreset { index: 2 });
    app.send(Event::DeletePreset { index: 2 });
    app.flush();
    assert_eq!(app.current(), MIXING);
    assert_eq!(app.disk.trash, [MASTERING_FILE]);
    // The first one: the new first takes over.
    app.send(Event::SwitchPreset { index: 0 });
    app.send(Event::DeletePreset { index: 0 });
    assert_eq!(app.current(), MIXING);
    // The last one stays.
    while app.names().len() > 1 {
        app.send(Event::DeletePreset { index: 1 });
    }
    app.send(Event::DeletePreset { index: 0 });
    app.flush();
    assert_eq!(app.names(), [MIXING]);
}

#[test]
fn managing_names_copies_and_order() {
    let mut app = App::first_launch();
    app.send(Event::DuplicatePreset { index: 0 });
    app.flush();
    let copy = format!("{TOP_BAR} (2)");
    assert_eq!(app.names()[..4], [TOP_BAR, &copy, MIXING, MASTERING]);
    assert!(
        !app.scene().presets.list[1].built_in,
        "a copy isn't a built-in"
    );
    app.send(Event::RenamePreset {
        index: 1,
        name: MIXING,
    });
    assert_eq!(
        app.names()[1],
        format!("{MIXING} (2)"),
        "a taken name gets (2)"
    );

    app.send(Event::SetEdge(Edge::Right));
    app.send(Event::SavePresetAsNew);
    app.flush();
    assert_eq!(app.current(), copy);
    assert_eq!(app.edge(), Some(Edge::Right));

    app.send(Event::MovePreset { from: 4, to: 0 });
    let order = app.names();
    let app = app.relaunch();
    let mut app = app;
    assert_eq!(app.names(), order, "the order is kept");
}

#[test]
fn shortcuts_follow_the_list_order() {
    let mut app = App::first_launch();
    app.send(Event::PresetShortcut { number: 3 });
    assert_eq!(app.current(), MASTERING);
    app.send(Event::MovePreset { from: 2, to: 0 });
    app.send(Event::PresetShortcut { number: 2 });
    assert_eq!(app.current(), TOP_BAR);
    // Numbers past the list, or 0, do nothing.
    app.send(Event::PresetShortcut { number: 9 });
    app.send(Event::PresetShortcut { number: 0 });
    assert_eq!(app.current(), TOP_BAR);
}

fn plugin(id: u64, name: &str) -> SendPlugin {
    SendPlugin {
        id,
        name: name.to_owned(),
        colour: 0x33_66_99,
        mono: false,
        sample_rate: 48_000,
        state: SendPluginState::Live,
        outdated: false,
        host_pid: 1,
    }
}

#[test]
fn a_loaded_preset_finds_its_send_plugins_by_id_then_name() {
    let mut app = App::first_launch();
    app.send(Event::SetListenTo(ListenTo::SendPlugins));
    let plugins = [plugin(1, "Kick"), plugin(2, "Bass")];
    app.send(Event::SendPlugins(&plugins));
    app.send(Event::PickSendPlugin { meter: 0, id: 1 });
    app.send(Event::PickSendPlugin { meter: 1, id: 2 });
    app.send(Event::PickSendPlugin { meter: 2, id: 2 });
    app.send(Event::PickSendPlugin { meter: 3, id: 2 });
    app.send(Event::PickSendPlugin { meter: 7, id: 2 });

    // Next session: the DAW gave Kick a new ID; Bass kept its own; no Hats.
    let mut app = app.relaunch();
    let plugins = [plugin(7, "Kick"), plugin(2, "Bass")];
    app.send(Event::SendPlugins(&plugins));
    let scene = app.scene();
    let mut meters: Vec<_> = scene.windows[0].meters.iter().collect();
    meters.sort_by_key(|m| m.meter);
    let picked: Vec<Option<u64>> = meters.iter().map(|m| m.picked).collect();
    assert_eq!(picked, [Some(7), Some(2), Some(2), Some(2), Some(2)]);

    // A Send Plugin that isn't there is waited for.
    let plugins = [plugin(2, "Bass")];
    app.send(Event::SendPlugins(&plugins));
    let scene = app.scene();
    let waiting = &scene.windows[0].meters[0].state;
    assert!(matches!(waiting, MeterState::WaitingFor(name) if name == "Kick"));
    let _ = WindowKey::Bar;
}

#[test]
#[ignore = "prints a Preset file to look at"]
fn print_a_preset_file() {
    println!(
        "{}",
        PresetData::built_in(dasmeter_core::BuiltIn::Mastering1).to_toml()
    );
}

#[test]
fn a_saved_copy_isnt_taken_for_a_built_in_after_relaunch() {
    let mut app = App::first_launch();
    app.send(Event::SavePresetAsNew);
    app.flush();
    let mut app = app.relaunch();
    let list = app.scene().presets.list;
    let copy = list
        .iter()
        .find(|p| p.name == format!("{TOP_BAR} (2)"))
        .unwrap();
    assert!(!copy.built_in);
}

#[test]
fn a_phase_scopes_overlay_and_offset_are_saved() {
    use dasmeter_core::{MeterKind, MeterSettings};
    let mut app = App::first_launch();
    app.send(Event::SetListenTo(ListenTo::SendPlugins));
    let plugins = [plugin(1, "Kick"), plugin(2, "Bass")];
    app.send(Event::SendPlugins(&plugins));
    let MeterSettings::PhaseScope(mut settings) = MeterSettings::default_of(MeterKind::PhaseScope)
    else {
        unreachable!()
    };
    settings.overlay_offset = 7.0;
    app.send(Event::SetMeter {
        meter: 0,
        settings: MeterSettings::PhaseScope(settings),
    });
    app.send(Event::PickSendPlugin { meter: 0, id: 1 });
    app.send(Event::PickOverlay {
        meter: 0,
        id: Some(2),
    });

    // Next session: Bass came back under a new ID, found by name.
    let mut app = app.relaunch();
    let plugins = [plugin(1, "Kick"), plugin(5, "Bass")];
    app.send(Event::SendPlugins(&plugins));
    let scene = app.scene();
    let meter = &scene.windows[0].meters[0];
    assert_eq!(meter.overlay.as_ref().and_then(|o| o.picked), Some(5));
    let MeterSettings::PhaseScope(settings) = meter.settings else {
        panic!("{:?}", meter.settings)
    };
    assert_eq!(settings.overlay_offset, 7.0);
}

#[test]
fn every_built_in_can_be_read_back_after_a_relaunch() {
    let mut app = App::first_launch();
    // Open and change each so each is saved by this version.
    let count = app.scene().presets.list.len();
    for index in 0..count {
        app.send(Event::SwitchPreset { index });
        app.wait(AUTOSAVE_DELAY * 2);
    }
    let mut app = app.relaunch();
    let broken: Vec<String> = app
        .scene()
        .presets
        .list
        .iter()
        .filter(|p| p.broken)
        .map(|p| p.name.clone())
        .collect();
    assert!(broken.is_empty(), "{broken:?}");
}

#[test]
fn each_built_in_reads_back_as_written() {
    for built_in in dasmeter_core::BuiltIn::ALL {
        let text = PresetData::built_in(built_in).to_toml();
        let back: Result<PresetData, _> = toml::from_str(&text);
        assert!(
            back.is_ok(),
            "{}: {:?}\n{text}",
            built_in.name(),
            back.err()
        );
    }
}

#[test]
fn a_preset_with_a_large_send_plugin_id_reads_back() {
    let mut app = App::first_launch();
    app.send(Event::SetListenTo(ListenTo::SendPlugins));
    let big = u64::MAX - 7;
    let plugins = [plugin(big, "Kick")];
    app.send(Event::SendPlugins(&plugins));
    app.send(Event::PickSendPlugin { meter: 0, id: big });
    let mut app = app.relaunch();
    let broken: Vec<String> = app
        .scene()
        .presets
        .list
        .iter()
        .filter(|p| p.broken)
        .map(|p| p.name.clone())
        .collect();
    assert!(broken.is_empty(), "{broken:?}");
}

#[test]
fn a_file_saved_with_a_too_large_id_is_repaired_on_reading() {
    let mut app = with_own_preset();
    app.send(Event::SetListenTo(ListenTo::SendPlugins));
    let big = u64::MAX - 7;
    app.send(Event::SendPlugins(&[plugin(big, "Kick")]));
    app.send(Event::PickSendPlugin { meter: 0, id: big });
    app.wait(AUTOSAVE_DELAY * 2);
    // Earlier versions wrote the ID past TOML's integer range, which no
    // TOML reader accepts.
    let mut disk = app.disk.clone();
    let text = disk.files[OWN_FILE].replace("id = -8", "id = 18446744073709551608");
    assert!(text.contains("18446744073709551608"), "{text}");
    disk.files.insert(OWN_FILE.into(), text);

    let mut app = App::launch(disk);
    app.send(Event::SendPlugins(&[plugin(big, "Kick")]));
    let scene = app.scene();
    assert!(scene.presets.list.iter().all(|p| !p.broken));
    assert_eq!(scene.windows[0].meters[0].picked, Some(big));
}

#[test]
fn float_on_top_from_before_is_turned_off_once() {
    // As 0.1.1 left it: a built-in and a Preset of the user's, both with the
    // Bar on top because that was the default.
    let mut disk = App::first_launch().relaunch().disk;
    let own = PresetData {
        name: "Mine".into(),
        ..PresetData::default()
    };
    disk.files.insert("mine.toml".into(), own.to_toml());
    for text in disk.files.values_mut() {
        *text = text.replace("NormalWindow", "FloatOnTop");
    }
    let settings = disk.settings.take().unwrap();
    assert!(settings.contains("float_turned_off = true"));
    disk.settings = Some(settings.replace("float_turned_off = true\n", ""));

    let mut app = App::launch(disk);
    assert!(app.scene().windows.iter().all(|w| !w.on_top));
    for (name, text) in &app.disk.files {
        assert!(!text.contains("FloatOnTop"), "{name}");
    }
    // Turned on by the user, it stays on.
    app.send(Event::ToggleOnTop);
    let mut app = app.relaunch();
    assert!(app.scene().windows[0].on_top);
}
