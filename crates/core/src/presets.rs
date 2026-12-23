//! Presets: saved setups as TOML files in the presets folder, the built-ins,
//! `settings.toml`, and what the app does with them (switch, auto-save,
//! Revert, manage).
//!
//! The core never touches the disk: the shell hands it the folder's files and
//! carries out the [`PresetOp`]s it returns, so tests run on files in memory.

use serde::{Deserialize, Serialize};

use crate::layout::{BarLayout, LayoutMode, ScreenMode};
use crate::meters::MeterSettings;
use crate::panes::{Node, WindowLayout};
use crate::settings::DEFAULT_FRAME_RATE_CAP;
use crate::sources::{ListenTo, Pick};
use crate::theme::{Colour, LIGHT, MIXING_PRODUCING, Role};

/// The Preset file layout's version.
pub const PRESET_VERSION: u32 = 1;
/// The `settings.toml` layout's version.
pub const SETTINGS_VERSION: u32 = 1;
/// The settings file's name, next to the presets folder.
pub const SETTINGS_FILE: &str = "settings.toml";

/// The built-in Presets: bundled `.dasmeter-preset` files, each with its
/// own Theme. A file naming a built-in this version doesn't have (one of
/// the earlier ones) reads as a Preset of its own.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum BuiltIn {
    /// Window mode for mastering: Spectrum over Tonal Balance on top;
    /// Stereo Bands, Waveform, Loudness Meter and Stereometer below.
    #[serde(rename = "mastering-1.0")]
    Mastering1,
    /// Window mode for mixing and producing: Spectrum and Stereo Bands on
    /// top; Waveform, Loudness Meter and Stereometer below.
    #[serde(rename = "mixing-producing-1.0")]
    MixingProducing1,
    /// A Bar along the top edge for producing: Waveform, Spectrogram,
    /// Stereometer and a Mid/Side Spectrum.
    #[serde(rename = "producing-top-bar-1.0")]
    ProducingTopBar1,
}

/// Reads `built_in`, taking a built-in this version doesn't have as none.
fn known_built_in<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> Result<Option<BuiltIn>, D::Error> {
    let name = Option::<String>::deserialize(deserializer)?;
    Ok(name.and_then(|name| BuiltIn::deserialize(toml::Value::String(name)).ok()))
}

/// The built-ins' files.
const MASTERING_1: &str = include_str!("../presets/mastering-1.0.dasmeter-preset");
const MIXING_PRODUCING_1: &str = include_str!("../presets/mixing-producing-1.0.dasmeter-preset");
const PRODUCING_TOP_BAR_1: &str = include_str!("../presets/producing-top-bar-1.0.dasmeter-preset");

impl BuiltIn {
    /// The built-ins, in the order they're listed. The first is
    /// what a new install opens with: a Bar, which the first-launch card
    /// sits beside.
    pub const ALL: [BuiltIn; 3] = [
        BuiltIn::ProducingTopBar1,
        BuiltIn::MixingProducing1,
        BuiltIn::Mastering1,
    ];

    pub fn name(self) -> &'static str {
        match self {
            BuiltIn::Mastering1 => "Mastering 1.0",
            BuiltIn::MixingProducing1 => "Mixing/Producing 1.0",
            BuiltIn::ProducingTopBar1 => "Producing Top-Bar 1.0",
        }
    }

    fn file_name(self) -> String {
        let name = self.name().to_lowercase().replace([' ', '/'], "-");
        format!("{name}.toml")
    }

    /// Its bundled file, read: the Preset and its Theme.
    fn bundled(self) -> crate::sharing::Imported {
        let text = match self {
            BuiltIn::Mastering1 => MASTERING_1,
            BuiltIn::MixingProducing1 => MIXING_PRODUCING_1,
            BuiltIn::ProducingTopBar1 => PRODUCING_TOP_BAR_1,
        };
        crate::sharing::SharedPreset::from_toml(text).expect("a bundled Preset reads")
    }

    /// The Themes the built-ins come with.
    pub fn themes() -> Vec<crate::theme::Theme> {
        BuiltIn::ALL
            .into_iter()
            .flat_map(|kind| kind.bundled().themes)
            .collect()
    }
}

/// The set of built-ins copied in: 1 and 2 were earlier versions' own; 3 the
/// bundled ones (Producing Top-Bar, Mixing/Producing and Mastering 1.0).
const BUILT_INS_VERSION: u32 = 3;

/// A Meter as a Preset saves it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct MeterPreset {
    pub settings: MeterSettings,
    /// The Send Plugin it picked: found again by ID, then by name, else waited for.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub send_plugin: Option<Pick>,
    /// A Phase Scope's Overlay Source, found again the same way.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub overlay: Option<Pick>,
    #[serde(default)]
    pub show_source_label: bool,
    /// Its own colours for single roles, over the Theme's.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub overrides: Vec<RoleColour>,
    /// The Reference curve a Spectrum shows, by name.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reference: Option<String>,
}

/// One colour role override.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RoleColour {
    pub role: Role,
    pub colour: Colour,
}

/// The Theme a Preset uses: one name twice, or a light/dark pair.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ThemeRef {
    pub light: String,
    pub dark: String,
}

impl Default for ThemeRef {
    fn default() -> Self {
        ThemeRef {
            light: LIGHT.to_owned(),
            dark: MIXING_PRODUCING.to_owned(),
        }
    }
}

/// Everything a Preset holds.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct PresetData {
    pub version: u32,
    pub name: String,
    /// Which built-in this was copied from, for Reset to built-in. (Its own
    /// default: a file without it is no built-in, whatever the struct default.)
    #[serde(
        default,
        deserialize_with = "known_built_in",
        skip_serializing_if = "Option::is_none"
    )]
    pub built_in: Option<BuiltIn>,
    pub mode: LayoutMode,
    pub listen_to: ListenTo,
    pub theme: ThemeRef,
    pub bar: BarLayout,
    pub window: WindowLayout,
    pub meters: Vec<MeterPreset>,
}

impl Default for PresetData {
    /// What a file leaves out is filled in from this: four Meters in a Bar.
    /// (Not a built-in: reading those files needs this default.)
    fn default() -> Self {
        let meters = default_meters();
        PresetData {
            version: PRESET_VERSION,
            name: "Bar".to_owned(),
            built_in: None,
            mode: LayoutMode::Bar,
            listen_to: ListenTo::SystemCapture,
            theme: ThemeRef::default(),
            bar: BarLayout::new(meters.len()),
            window: WindowLayout::mixing(),
            meters,
        }
    }
}

/// Each kind's default Meter: Waveform, Spectrum, Stereometer and Loudness.
fn default_meters() -> Vec<MeterPreset> {
    use crate::meters::MeterKind::*;
    [Waveform, Spectrum, Stereometer, Loudness]
        .into_iter()
        .map(|kind| MeterPreset {
            settings: MeterSettings::default_of(kind),
            send_plugin: None,
            overlay: None,
            show_source_label: false,
            overrides: Vec::new(),
            reference: None,
        })
        .collect()
}

impl PresetData {
    /// A built-in, as this version of Das-Meter bundles it.
    pub fn built_in(kind: BuiltIn) -> PresetData {
        PresetData {
            name: kind.name().to_owned(),
            built_in: Some(kind),
            ..kind.bundled().preset
        }
    }

    pub fn to_toml(&self) -> String {
        toml::to_string(self).expect("a Preset always serialises")
    }

    /// Keeps the layouts pointing at Meters that exist.
    pub fn sanitised(mut self) -> PresetData {
        if self.meters.is_empty() {
            self.meters = default_meters();
        }
        let count = self.meters.len();
        self.bar.meters.retain(|(m, _)| *m < count);
        self.bar.pop_outs.retain(|p| p.meter < count);
        if self.bar.meters.is_empty() {
            let share = 1.0 / count as f32;
            self.bar.meters = (0..count).map(|m| (m, share)).collect();
        }
        let total: f32 = self.bar.meters.iter().map(|(_, s)| s.max(0.0)).sum();
        for (_, share) in &mut self.bar.meters {
            *share = if total > 0.0 {
                share.max(0.0) / total
            } else {
                1.0 / count as f32
            };
        }
        if self.window.tree.meters().iter().any(|&m| m >= count) {
            self.window.tree = Node::Pane(0);
        }
        self.window.sanitise();
        self
    }
}

/// How a file was read.
enum Read {
    Current(PresetData),
    /// From an older version: the migrated data, and the original to keep as `.bak`.
    Migrated(PresetData),
    /// From a newer version: what this version understands. Read-only.
    Newer(PresetData),
    Broken,
}

/// Reads a Preset file, migrating older versions step by step.
fn read(text: &str) -> Read {
    let Ok(mut table) = text
        .parse::<toml::Table>()
        .or_else(|_| wrap_large_ids(text).parse::<toml::Table>())
    else {
        return Read::Broken;
    };
    let version = table
        .get("version")
        .and_then(toml::Value::as_integer)
        .unwrap_or(0);
    let migrated = version < i64::from(PRESET_VERSION);
    if version == 0 {
        migrate_0_to_1(&mut table);
    }
    let Ok(data) = toml::Value::Table(table).try_into::<PresetData>() else {
        return Read::Broken;
    };
    if data.name.trim().is_empty() {
        return Read::Broken;
    }
    let data = data.sanitised();
    if version > i64::from(PRESET_VERSION) {
        Read::Newer(data)
    } else if migrated {
        Read::Migrated(PresetData {
            version: PRESET_VERSION,
            ..data
        })
    } else {
        Read::Current(data)
    }
}

/// Earlier versions wrote Send Plugin IDs past TOML's integer range
/// (`id = 18446744073709551608`), which no TOML reader accepts: such an ID
/// is written as the signed number with the same bits, as [`Pick`] now
/// writes it.
pub(crate) fn wrap_large_ids(text: &str) -> String {
    text.lines()
        .map(|line| {
            let Some((key, value)) = line.split_once('=') else {
                return line.to_owned();
            };
            if key.trim() != "id" {
                return line.to_owned();
            }
            match value.trim().parse::<u64>() {
                Ok(id) if i64::try_from(id).is_err() => {
                    format!("{key}= {}", i64::from_ne_bytes(id.to_ne_bytes()))
                }
                _ => line.to_owned(),
            }
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// Version 0 (pre-release files, no `version` key) called the layout mode
/// `layout = "bar" | "window"`.
fn migrate_0_to_1(table: &mut toml::Table) {
    if let Some(layout) = table.remove("layout") {
        let mode = match layout.as_str() {
            Some("window") => "Window",
            _ => "Bar",
        };
        table.insert("mode".into(), mode.into());
    }
    table.insert("version".into(), 1.into());
}

/// A file in the presets folder, as the shell read it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PresetFile {
    pub file_name: String,
    pub text: String,
}

/// What the shell should do on disk.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PresetOp {
    /// Write a file in the presets folder (to a temporary file, then renamed).
    Write { file_name: String, contents: String },
    /// Write a file only if there's none by that name (the one-time `.bak`).
    WriteIfMissing { file_name: String, contents: String },
    /// Move a Preset file to the OS trash.
    Trash { file_name: String },
    /// Write `settings.toml`.
    Settings { contents: String },
}

/// What first launch shows once per install (see `onboarding`).
#[derive(Clone, Debug, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct FirstLaunch {
    pub built_ins_copied: bool,
    /// Which set of built-ins was copied in (see `BUILT_INS_VERSION`); 0 in
    /// a file from before the count was kept, which means the first three.
    pub built_ins_version: u32,
    /// The welcome card was answered (Start listening or ✕).
    pub welcome_shown: bool,
    /// Start listening was pressed: System Capture may run.
    pub listening_started: bool,
    pub send_plugin_note_shown: bool,
    pub virtual_desktop_tip_shown: bool,
    /// Presets from 0.1.1 and before had Float on Top on without anyone
    /// asking for it; it was turned off in them once.
    pub float_turned_off: bool,
}

/// An opt-in global hotkey for a Preset. None are assigned by default.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Hotkey {
    /// The Preset's file.
    pub preset: String,
    /// The key combination, such as "ctrl+alt+1".
    pub keys: String,
}

/// `settings.toml`: app settings that aren't in a Preset.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct StoredSettings {
    pub version: u32,
    /// The Preset that opens at launch: the last one used.
    pub last_preset: Option<String>,
    /// The Presets' order in the list (their files); others follow by name.
    pub order: Vec<String>,
    /// Off by default, and never prompted for.
    pub launch_at_login: bool,
    pub check_for_updates: bool,
    /// When the update check last ran, in seconds since the Unix epoch.
    pub last_update_check: u64,
    pub frame_rate_cap: u32,
    /// Draw at the display's refresh rate (see `AppSettings::match_display`).
    pub match_display: bool,
    pub show_in_dock: bool,
    pub hotkeys: Vec<Hotkey>,
    pub first_launch: FirstLaunch,
}

impl Default for StoredSettings {
    fn default() -> Self {
        StoredSettings {
            version: SETTINGS_VERSION,
            last_preset: None,
            order: Vec::new(),
            launch_at_login: false,
            check_for_updates: true,
            last_update_check: 0,
            frame_rate_cap: DEFAULT_FRAME_RATE_CAP,
            match_display: true,
            show_in_dock: true,
            hotkeys: Vec::new(),
            first_launch: FirstLaunch::default(),
        }
    }
}

/// A Preset as the menus list it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PresetInfo {
    /// Its name, or "<file> (can't be read)".
    pub name: String,
    pub file_name: String,
    /// Copied from a built-in: it can be reset.
    pub built_in: bool,
    /// From a newer Das-Meter: shown but never saved over.
    pub read_only: bool,
    /// Couldn't be read: listed, never opened or deleted.
    pub broken: bool,
}

/// The Presets for the scene.
#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct PresetScene {
    pub list: Vec<PresetInfo>,
    /// The Preset in use, by index into `list`.
    pub current: Option<usize>,
    /// The Preset changed since it was opened: Revert is offered.
    pub can_revert: bool,
}

enum State {
    Ok {
        data: Box<PresetData>,
        read_only: bool,
    },
    Broken,
}

struct Entry {
    file: String,
    state: State,
}

impl Entry {
    fn data(&self) -> Option<&PresetData> {
        match &self.state {
            State::Ok { data, .. } => Some(data),
            State::Broken => None,
        }
    }
}

/// The Preset library; see the module docs.
#[derive(Default)]
pub struct Presets {
    entries: Vec<Entry>,
    current: Option<usize>,
    /// The current Preset as it was opened, for Revert.
    opened: Option<PresetData>,
    pub settings: StoredSettings,
    ops: Vec<PresetOp>,
}

impl Presets {
    /// Reads the folder and `settings.toml`. On first launch (no settings, or
    /// built-ins not yet copied) the built-ins are copied in. Returns the
    /// Preset to open: the last used, else the first.
    pub fn load(&mut self, files: &[PresetFile], settings: Option<&str>) -> Option<PresetData> {
        self.settings = settings
            .and_then(|text| toml::from_str(text).ok())
            .unwrap_or_default();
        self.entries.clear();
        for file in files {
            if !file.file_name.ends_with(".toml") {
                continue;
            }
            let state = match read(&file.text) {
                Read::Current(data) => State::Ok {
                    data: Box::new(data),
                    read_only: false,
                },
                Read::Migrated(data) => {
                    self.ops.push(PresetOp::WriteIfMissing {
                        file_name: format!("{}.bak", file.file_name),
                        contents: file.text.clone(),
                    });
                    self.ops.push(PresetOp::Write {
                        file_name: file.file_name.clone(),
                        contents: data.to_toml(),
                    });
                    State::Ok {
                        data: Box::new(data),
                        read_only: false,
                    }
                }
                Read::Newer(data) => State::Ok {
                    data: Box::new(data),
                    read_only: true,
                },
                Read::Broken => State::Broken,
            };
            self.entries.push(Entry {
                file: file.file_name.clone(),
                state,
            });
        }
        if !self.settings.first_launch.built_ins_copied {
            for kind in BuiltIn::ALL {
                let file = kind.file_name();
                if self.entries.iter().any(|e| e.file == file) {
                    continue;
                }
                let data = PresetData::built_in(kind);
                self.ops.push(PresetOp::Write {
                    file_name: file.clone(),
                    contents: data.to_toml(),
                });
                self.entries.push(Entry {
                    file,
                    state: State::Ok {
                        data: Box::new(data),
                        read_only: false,
                    },
                });
            }
            self.settings.first_launch.built_ins_copied = true;
            self.settings.first_launch.built_ins_version = BUILT_INS_VERSION;
            if self.settings.order.is_empty() {
                self.settings.order = BuiltIn::ALL.map(BuiltIn::file_name).to_vec();
            }
        } else if self.settings.first_launch.built_ins_version < BUILT_INS_VERSION {
            self.add_later_built_ins();
        }
        self.turn_float_off_once();
        self.sort();
        let last = self.settings.last_preset.clone();
        let index = last
            .and_then(|file| self.position(&file))
            .filter(|&i| self.entries[i].data().is_some())
            .or_else(|| self.entries.iter().position(|e| e.data().is_some()));
        self.open(index)
    }

    /// The list in the saved order; files not in it follow, by name.
    fn sort(&mut self) {
        let order = &self.settings.order;
        let rank = |file: &str| order.iter().position(|f| f == file).unwrap_or(usize::MAX);
        self.entries.sort_by(|a, b| {
            rank(&a.file)
                .cmp(&rank(&b.file))
                .then_with(|| a.file.cmp(&b.file))
        });
        self.settings.order = self.entries.iter().map(|e| e.file.clone()).collect();
    }

    /// Up to 0.1.1 every Preset's Bar floated on top by default, which is
    /// saved in each. Turns that off, once: from then on it's the user's
    /// choice. A Window only floats if someone chose it, so that stays,
    /// except in the built-ins, which are as they came.
    fn turn_float_off_once(&mut self) {
        if self.settings.first_launch.float_turned_off {
            return;
        }
        self.settings.first_launch.float_turned_off = true;
        for entry in &mut self.entries {
            let State::Ok {
                data,
                read_only: false,
            } = &mut entry.state
            else {
                continue;
            };
            let bar = data.bar.screen == ScreenMode::FloatOnTop;
            let window = data.built_in.is_some() && data.window.on_top;
            if !bar && !window {
                continue;
            }
            if bar {
                data.bar.screen = ScreenMode::NormalWindow;
            }
            if window {
                data.window.on_top = false;
            }
            self.ops.push(PresetOp::Write {
                file_name: entry.file.clone(),
                contents: data.to_toml(),
            });
        }
    }

    /// For an install from before these built-ins: copies them in once, at
    /// the end of the list. Its own Presets, earlier built-ins' copies among
    /// them, stay.
    fn add_later_built_ins(&mut self) {
        for kind in BuiltIn::ALL {
            let file = kind.file_name();
            if self.position(&file).is_none() {
                let data = PresetData::built_in(kind);
                self.ops.push(PresetOp::Write {
                    file_name: file.clone(),
                    contents: data.to_toml(),
                });
                self.entries.push(Entry {
                    file: file.clone(),
                    state: State::Ok {
                        data: Box::new(data),
                        read_only: false,
                    },
                });
            }
            // An empty order lists by name: the new ones fit in there too.
            if !self.settings.order.is_empty() && !self.settings.order.contains(&file) {
                self.settings.order.push(file);
            }
        }
        self.settings.first_launch.built_ins_version = BUILT_INS_VERSION;
        self.save_settings();
    }

    fn position(&self, file: &str) -> Option<usize> {
        self.entries.iter().position(|e| e.file == file)
    }

    pub(crate) fn save_settings(&mut self) {
        self.ops
            .retain(|op| !matches!(op, PresetOp::Settings { .. }));
        self.ops.push(PresetOp::Settings {
            contents: toml::to_string(&self.settings).expect("settings always serialise"),
        });
    }

    /// Makes `index` the current Preset and returns its data to apply.
    fn open(&mut self, index: Option<usize>) -> Option<PresetData> {
        let data = index.and_then(|i| self.entries[i].data().cloned());
        self.current = index.filter(|_| data.is_some());
        self.opened.clone_from(&data);
        self.settings.last_preset = self.current.map(|i| self.entries[i].file.clone());
        self.save_settings();
        data
    }

    fn read_only(&self, index: usize) -> bool {
        matches!(
            self.entries[index].state,
            State::Ok {
                read_only: true,
                ..
            }
        )
    }

    /// The Preset just opened, as the app put it into effect: what changes
    /// are measured from.
    pub fn opened_as(&mut self, data: PresetData) {
        if let Some(opened) = &mut self.opened {
            *opened = PresetData {
                name: std::mem::take(&mut opened.name),
                built_in: opened.built_in,
                ..data
            };
        }
    }

    /// Whether the current Preset is a built-in: changes go into a copy.
    pub fn current_built_in(&self) -> bool {
        self.current
            .and_then(|i| self.entries[i].data())
            .is_some_and(|d| d.built_in.is_some())
    }

    /// Saves `data` over the current Preset if it changed, never over a
    /// read-only one. A built-in stays as it was: only where its window sits
    /// is kept in it, and any other change becomes a new Preset, "<name>
    /// copy" at the end of the list, which is in use from then on. Returns
    /// whether it saved.
    pub fn save_current(&mut self, mut data: PresetData) -> bool {
        let Some(i) = self.current else { return false };
        if self.read_only(i) {
            return false;
        }
        if self.current_built_in() {
            let place = |to: &mut PresetData| {
                to.window.frame = data.window.frame;
                to.window.display.clone_from(&data.window.display);
            };
            let mut unchanged = self.opened.clone().unwrap_or_default();
            place(&mut unchanged);
            let mut placed = self.entries[i].data().cloned().unwrap_or_default();
            place(&mut placed);
            data.name.clone_from(&unchanged.name);
            data.built_in = unchanged.built_in;
            if data != unchanged {
                self.save_as_copy(data);
                return true;
            }
            data = placed;
        }
        let entry = &mut self.entries[i];
        let State::Ok { data: saved, .. } = &mut entry.state else {
            return false;
        };
        // The name and built-in origin belong to the file, not the app state.
        let data = PresetData {
            name: saved.name.clone(),
            built_in: saved.built_in,
            ..data
        };
        if **saved == data {
            return false;
        }
        **saved = data;
        let contents = saved.to_toml();
        let file_name = entry.file.clone();
        self.ops
            .retain(|op| !matches!(op, PresetOp::Write { file_name: f, .. } if *f == file_name));
        self.ops.push(PresetOp::Write {
            file_name,
            contents,
        });
        true
    }

    /// A changed built-in as a Preset of its own, in use from now on. Listed
    /// last, so the others keep their places and shortcuts. Revert still
    /// goes back to how the built-in was opened.
    fn save_as_copy(&mut self, data: PresetData) {
        let name = format!("{} copy", data.name);
        let at = self.add(PresetData { name, ..data }, None);
        let name = data_name(&self.entries[at]);
        self.current = Some(at);
        if let Some(opened) = &mut self.opened {
            opened.name = name;
            opened.built_in = None;
        }
        self.settings.last_preset = Some(self.entries[at].file.clone());
        self.save_settings();
    }

    /// Switches to the Preset at `index`. The caller saves the current one first.
    pub fn switch(&mut self, index: usize) -> Option<PresetData> {
        if index >= self.entries.len() || Some(index) == self.current {
            return None;
        }
        self.entries[index].data()?;
        self.open(Some(index))
    }

    /// Cmd/Ctrl+1–9: the n-th Preset in list order.
    pub fn shortcut(&mut self, number: usize) -> Option<PresetData> {
        self.switch(number.checked_sub(1)?)
    }

    /// The current Preset as it was opened.
    pub fn opened(&self) -> Option<&PresetData> {
        self.opened.as_ref()
    }

    fn unique_name(&self, base: &str) -> String {
        let taken = |n: &str| {
            self.entries
                .iter()
                .any(|e| e.data().is_some_and(|d| d.name == n))
        };
        if !taken(base) {
            return base.to_owned();
        }
        (2..)
            .map(|n| format!("{base} ({n})"))
            .find(|name| !taken(name))
            .expect("some number is free")
    }

    fn file_for(&self, name: &str) -> String {
        let slug: String = name
            .chars()
            .map(|c| {
                if c.is_ascii_alphanumeric() {
                    c.to_ascii_lowercase()
                } else {
                    '-'
                }
            })
            .collect();
        // One dash between words, however many other characters stood there.
        let slug = slug
            .split('-')
            .filter(|part| !part.is_empty())
            .collect::<Vec<_>>()
            .join("-");
        let slug = if slug.is_empty() { "preset" } else { &slug };
        let first = format!("{slug}.toml");
        if self.position(&first).is_none() {
            return first;
        }
        (2..)
            .map(|n| format!("{slug}-{n}.toml"))
            .find(|f| self.position(f).is_none())
            .expect("some number is free")
    }

    /// Adds a new Preset after `after` holding `data` under a free name.
    fn add(&mut self, data: PresetData, after: Option<usize>) -> usize {
        let name = self.unique_name(&data.name);
        let file = self.file_for(&name);
        let data = PresetData {
            name,
            built_in: None,
            version: PRESET_VERSION,
            ..data
        };
        self.ops.push(PresetOp::Write {
            file_name: file.clone(),
            contents: data.to_toml(),
        });
        let at = after.map_or(self.entries.len(), |i| i + 1);
        self.entries.insert(
            at,
            Entry {
                file,
                state: State::Ok {
                    data: Box::new(data),
                    read_only: false,
                },
            },
        );
        if let Some(current) = self.current.filter(|&c| c >= at) {
            self.current = Some(current + 1);
        }
        self.settings.order = self.entries.iter().map(|e| e.file.clone()).collect();
        at
    }

    /// Save as new: the app's current state as a new Preset, which becomes current.
    pub fn save_as_new(&mut self, data: PresetData) -> Option<PresetData> {
        let base = self
            .current
            .and_then(|i| self.entries[i].data())
            .map_or_else(|| "Preset".to_owned(), |d| d.name.clone());
        let at = self.add(PresetData { name: base, ..data }, self.current);
        self.open(Some(at))
    }

    /// An imported Preset: added at the end under a free name, and opened.
    pub fn import(&mut self, data: PresetData) -> Option<PresetData> {
        let at = self.add(data, None);
        self.open(Some(at))
    }

    /// The current Preset's name.
    pub fn current_name(&self) -> Option<String> {
        let i = self.current?;
        self.entries[i].data().map(|d| d.name.clone())
    }

    /// A copy of the Preset at `index`, listed after it.
    pub fn duplicate(&mut self, index: usize) -> bool {
        let Some(data) = self.entries.get(index).and_then(Entry::data).cloned() else {
            return false;
        };
        self.add(data, Some(index));
        self.save_settings();
        true
    }

    /// Renames the Preset at `index`; a taken name gets " (2)".
    pub fn rename(&mut self, index: usize, name: &str) -> bool {
        let name = name.trim();
        if name.is_empty() || index >= self.entries.len() || self.read_only(index) {
            return false;
        }
        if self.entries[index].data().is_none_or(|d| d.name == name) {
            return false;
        }
        let name = self.unique_name(name);
        let entry = &mut self.entries[index];
        let State::Ok { data, .. } = &mut entry.state else {
            return false;
        };
        data.name = name;
        let contents = data.to_toml();
        self.ops.push(PresetOp::Write {
            file_name: entry.file.clone(),
            contents,
        });
        if Some(index) == self.current
            && let Some(opened) = &mut self.opened
        {
            opened.name = data_name(&self.entries[index]);
        }
        true
    }

    /// A Theme was renamed: every Preset that uses it follows.
    pub fn rename_theme(&mut self, old: &str, new: &str) {
        let follow = |theme: &mut ThemeRef| {
            let mut changed = false;
            for name in [&mut theme.light, &mut theme.dark] {
                if name == old {
                    *name = new.to_owned();
                    changed = true;
                }
            }
            changed
        };
        for entry in &mut self.entries {
            let State::Ok {
                data,
                read_only: false,
            } = &mut entry.state
            else {
                continue;
            };
            if follow(&mut data.theme) {
                self.ops.push(PresetOp::Write {
                    file_name: entry.file.clone(),
                    contents: data.to_toml(),
                });
            }
        }
        if let Some(opened) = &mut self.opened {
            follow(&mut opened.theme);
        }
    }

    /// Moves the Preset at `from` to `to` in the list.
    pub fn reorder(&mut self, from: usize, to: usize) -> bool {
        if from >= self.entries.len() || to >= self.entries.len() || from == to {
            return false;
        }
        let entry = self.entries.remove(from);
        self.entries.insert(to, entry);
        if let Some(current) = self.current {
            self.current = Some(if current == from {
                to
            } else if from < current && current <= to {
                current - 1
            } else if to <= current && current < from {
                current + 1
            } else {
                current
            });
        }
        self.settings.order = self.entries.iter().map(|e| e.file.clone()).collect();
        self.save_settings();
        true
    }

    /// Deletes the Preset at `index` to the trash. Deleting the current one
    /// switches to the one above (returned to apply). The last readable Preset,
    /// and unreadable files, are never deleted.
    pub fn delete(&mut self, index: usize) -> Option<PresetData> {
        let readable = self.entries.iter().filter(|e| e.data().is_some()).count();
        match self.entries.get(index) {
            Some(entry) if entry.data().is_some() && readable > 1 => {}
            _ => return None,
        }
        let entry = self.entries.remove(index);
        self.ops.push(PresetOp::Trash {
            file_name: entry.file,
        });
        self.settings.order = self.entries.iter().map(|e| e.file.clone()).collect();
        match self.current {
            Some(current) if current == index => {
                // The one above, or the new first; skipping unreadable ones.
                let above = (0..index.min(self.entries.len()))
                    .rev()
                    .chain(index..self.entries.len())
                    .find(|&i| self.entries[i].data().is_some());
                self.open(above)
            }
            Some(current) if current > index => {
                self.current = Some(current - 1);
                self.save_settings();
                None
            }
            _ => {
                self.save_settings();
                None
            }
        }
    }

    /// Reset to built-in: the Preset at `index` takes this version's built-in
    /// again. Returns the data to apply if it's the current Preset.
    pub fn reset(&mut self, index: usize) -> Option<PresetData> {
        let kind = self
            .entries
            .get(index)
            .and_then(Entry::data)
            .and_then(|d| d.built_in)?;
        let data = PresetData::built_in(kind);
        let file_name = self.entries[index].file.clone();
        self.ops.push(PresetOp::Write {
            file_name,
            contents: data.to_toml(),
        });
        self.entries[index].state = State::Ok {
            data: Box::new(data.clone()),
            read_only: false,
        };
        if Some(index) == self.current {
            self.opened = Some(data.clone());
            Some(data)
        } else {
            None
        }
    }

    pub fn current_index(&self) -> Option<usize> {
        self.current
    }

    /// The disk work since the last call.
    pub fn take_ops(&mut self) -> Vec<PresetOp> {
        std::mem::take(&mut self.ops)
    }

    pub fn scene(&self, changed_since_opened: bool) -> PresetScene {
        PresetScene {
            list: self
                .entries
                .iter()
                .map(|e| match &e.state {
                    State::Ok { data, read_only } => PresetInfo {
                        name: if *read_only {
                            format!("{} (newer, read-only)", data.name)
                        } else {
                            data.name.clone()
                        },
                        file_name: e.file.clone(),
                        built_in: data.built_in.is_some(),
                        read_only: *read_only,
                        broken: false,
                    },
                    State::Broken => PresetInfo {
                        name: format!("{} (can't be read)", e.file),
                        file_name: e.file.clone(),
                        built_in: false,
                        read_only: false,
                        broken: true,
                    },
                })
                .collect(),
            current: self.current,
            can_revert: changed_since_opened,
        }
    }
}

fn data_name(entry: &Entry) -> String {
    entry.data().map(|d| d.name.clone()).unwrap_or_default()
}
