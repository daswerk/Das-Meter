//! Window mode: one window split into panes, one Meter per pane.

use std::time::Duration;

use dasmeter_analysis::signals::{both, frames, sine};
use dasmeter_core::{
    AppCore, Direction, Divider, Event, Frame, LayoutMode, MeterKind, MeterState, MeterView, Rect,
    Scene, WindowKey, WindowScene,
};

const RATE: u32 = 48_000;
const WAVEFORM: usize = 0;
const SPECTRUM: usize = 1;
const STEREOMETER: usize = 2;
const LOUDNESS: usize = 3;

struct App {
    core: AppCore,
    now: Duration,
}

impl App {
    fn window_mode() -> App {
        let mut app = App {
            core: AppCore::new(),
            now: Duration::ZERO,
        };
        app.send(Event::CaptureStarted { sample_rate: RATE });
        app.send(Event::SetMode(LayoutMode::Window));
        app
    }

    fn send(&mut self, event: Event) {
        self.core.handle(event, self.now);
    }

    fn feed(&mut self, seconds: f64) {
        let audio = both(&sine(RATE, 1_000.0, -12.0, 0.0, frames(RATE, seconds)));
        for block in audio.chunks(1024) {
            self.now += Duration::from_secs_f64(512.0 / f64::from(RATE));
            self.core.handle(Event::Audio(block), self.now);
        }
    }

    fn scene(&mut self) -> &Scene {
        self.now += Duration::from_millis(40);
        self.core.decide(self.now);
        self.core.scene().unwrap()
    }

    fn main(&mut self) -> WindowScene {
        let scene = self.scene();
        assert_eq!(scene.windows.len(), 1, "Window mode has one window");
        scene.windows[0].clone()
    }

    /// Each pane's Meter and frame.
    fn panes(&mut self) -> Vec<(usize, Frame)> {
        self.main()
            .meters
            .iter()
            .map(|m| (m.meter, m.frame))
            .collect()
    }

    fn frame_of(&mut self, meter: usize) -> Frame {
        self.panes()
            .into_iter()
            .find(|(m, _)| *m == meter)
            .unwrap()
            .1
    }

    fn divider(&mut self, direction: Direction, contains: Frame) -> Divider {
        self.main()
            .dividers
            .into_iter()
            .find(|d| d.direction == direction && d.area == contains)
            .unwrap_or_else(|| panic!("no {direction:?} divider over {contains:?}"))
    }
}

fn near(a: f32, b: f32) -> bool {
    (a - b).abs() < 1e-4
}

#[test]
fn window_mode_starts_as_the_mixing_layout() {
    let mut app = App::window_mode();
    let window = app.main();
    assert_eq!(window.key, WindowKey::Main);
    assert!(!window.on_top);
    // The Spectrum on top, full width; Waveform, Loudness Meter and Stereometer below.
    let spectrum = app.frame_of(SPECTRUM);
    assert!(near(spectrum.width, 1.0) && near(spectrum.height, 0.5));
    let below: Vec<usize> = app
        .panes()
        .into_iter()
        .filter(|(_, f)| near(f.y, 0.5))
        .map(|(m, _)| m)
        .collect();
    assert_eq!(below, [WAVEFORM, LOUDNESS, STEREOMETER]);
}

#[test]
fn a_pane_splits_side_by_side_or_stacked() {
    let mut app = App::window_mode();
    app.send(Event::SplitPane {
        meter: SPECTRUM,
        direction: Direction::SideBySide,
    });
    let panes = app.panes();
    assert_eq!(panes.len(), 5);
    // The new pane is a second Spectrum in the right half of the top.
    let (new, frame) = panes
        .iter()
        .copied()
        .find(|(m, f)| *m != SPECTRUM && near(f.y, 0.0))
        .unwrap();
    assert!(near(frame.x, 0.5) && near(frame.width, 0.5));
    let scene = app.scene().clone();
    let settings = |meter: usize| {
        scene.windows[0]
            .meters
            .iter()
            .find(|m| m.meter == meter)
            .unwrap()
            .settings
    };
    assert_eq!(settings(new), settings(SPECTRUM));

    app.send(Event::SplitPane {
        meter: new,
        direction: Direction::Stacked,
    });
    assert_eq!(app.panes().len(), 6);
    assert!(near(app.frame_of(new).height, 0.25));
}

#[test]
fn a_new_pane_shows_live_audio_straight_away() {
    let mut app = App::window_mode();
    app.feed(1.0);
    app.send(Event::SplitPane {
        meter: LOUDNESS,
        direction: Direction::Stacked,
    });
    app.feed(1.0);
    let scene = app.scene().clone();
    let live = scene.windows[0]
        .meters
        .iter()
        .filter(|m| matches!(m.state, MeterState::Live(MeterView::Loudness { .. })))
        .count();
    assert_eq!(live, 2);
}

#[test]
fn dragging_a_divider_sets_its_ratio() {
    let mut app = App::window_mode();
    let whole = Frame {
        x: 0.0,
        y: 0.0,
        width: 1.0,
        height: 1.0,
    };
    let top = app.divider(Direction::Stacked, whole);
    // The split between Spectrum and the row below, dragged to 70 % down.
    app.send(Event::MoveSplit {
        split: top.split,
        at: 0.7,
    });
    assert!(near(app.frame_of(SPECTRUM).height, 0.7));
    assert!(near(app.frame_of(WAVEFORM).height, 0.3));
    // Ratios keep every pane at least 5 % of its split.
    app.send(Event::MoveSplit {
        split: top.split,
        at: 1.0,
    });
    assert!(near(app.frame_of(SPECTRUM).height, 0.95));
}

#[test]
fn closing_a_pane_gives_its_space_to_the_sibling() {
    let mut app = App::window_mode();
    app.send(Event::ClosePane { meter: STEREOMETER });
    let panes = app.panes();
    assert_eq!(panes.len(), 3);
    // The Loudness Meter had shared its half with the Stereometer.
    let loudness = app.frame_of(LOUDNESS);
    assert!(near(loudness.x, 1.0 / 3.0) && near(loudness.width, 2.0 / 3.0));
    // Closing down to one pane, the last one stays.
    app.send(Event::ClosePane { meter: LOUDNESS });
    app.send(Event::ClosePane { meter: WAVEFORM });
    app.send(Event::ClosePane { meter: SPECTRUM });
    let panes = app.panes();
    assert_eq!(panes.len(), 1);
    assert!(near(panes[0].1.width, 1.0) && near(panes[0].1.height, 1.0));
}

#[test]
fn a_pane_can_show_another_meter() {
    let mut app = App::window_mode();
    app.send(Event::AssignMeter {
        meter: STEREOMETER,
        kind: MeterKind::Spectrum,
    });
    let scene = app.scene().clone();
    let pane = scene.windows[0]
        .meters
        .iter()
        .find(|m| m.meter == STEREOMETER)
        .unwrap();
    assert_eq!(pane.settings.kind(), MeterKind::Spectrum);
}

#[test]
fn switching_modes_keeps_each_layout() {
    let mut app = App::window_mode();
    app.send(Event::ClosePane { meter: STEREOMETER });
    let window_panes = app.panes();

    // Back to the Bar: all four Meters, as they were.
    app.send(Event::SetMode(LayoutMode::Bar));
    let scene = app.scene().clone();
    assert_eq!(scene.windows[0].key, WindowKey::Bar);
    let bar: Vec<usize> = scene.windows[0].meters.iter().map(|m| m.meter).collect();
    assert_eq!(bar, [0, 1, 2, 3]);
    app.send(Event::PopOut { meter: SPECTRUM });
    assert_eq!(app.scene().windows.len(), 2);

    // Window mode again: its panes as left; each mode has its own Pop-outs.
    app.send(Event::SetMode(LayoutMode::Window));
    assert_eq!(app.panes(), window_panes);
    app.send(Event::SetMode(LayoutMode::Bar));
    assert_eq!(app.scene().windows.len(), 2, "the Pop-out is still there");
}

#[test]
fn the_window_has_always_on_top_and_keeps_its_frame() {
    let mut app = App::window_mode();
    app.send(Event::ToggleOnTop);
    assert!(app.main().on_top);
    let frame = Rect {
        x: 100.0,
        y: 80.0,
        width: 900.0,
        height: 600.0,
    };
    app.send(Event::WindowMoved(frame));
    assert_eq!(app.main().frame, Some(frame));
    app.send(Event::ToggleOnTop);
    assert!(!app.main().on_top);
}

#[test]
fn clicks_and_menus_name_the_pane_under_the_pointer() {
    let mut app = App::window_mode();
    app.scene();
    app.send(Event::OpenMenu {
        window: WindowKey::Main,
        at: [0.9, 0.9],
    });
    assert_eq!(app.scene().menu.map(|m| m.meter), Some(STEREOMETER));
}

#[test]
fn only_the_shown_meters_are_fed() {
    let mut app = App::window_mode();
    app.send(Event::ClosePane { meter: WAVEFORM });
    app.feed(0.5);
    app.send(Event::SetMode(LayoutMode::Bar));
    let scene = app.scene().clone();
    // The Waveform was out of the layout: it has nothing to show yet.
    let waveform = &scene.windows[0].meters[WAVEFORM].state;
    let MeterState::Live(MeterView::Waveform { traces, .. }) = waveform else {
        panic!("{waveform:?}")
    };
    assert!(traces.iter().all(|t| t.is_empty()));
}

/// Right-clicks `meter` at (`u`, `v`) inside its pane and adds a Cepstrum
/// from the menu. Returns the new pane's frame.
fn add_from_menu(app: &mut App, meter: usize, [u, v]: [f32; 2]) -> Frame {
    let before: Vec<usize> = app.panes().into_iter().map(|(m, _)| m).collect();
    let f = app.frame_of(meter);
    app.send(Event::OpenMenu {
        window: WindowKey::Main,
        at: [f.x + u * f.width, f.y + v * f.height],
    });
    app.send(Event::AddMeter {
        meter,
        kind: MeterKind::Cepstrum,
    });
    app.panes()
        .into_iter()
        .find(|(m, _)| !before.contains(m))
        .expect("a pane was added")
        .1
}

#[test]
fn add_meter_goes_on_the_side_of_the_pane_that_was_right_clicked() {
    // The Spectrum is the top half, full width.
    let mut app = App::window_mode();
    let new = add_from_menu(&mut app, SPECTRUM, [0.5, 0.1]);
    assert!(near(new.y, 0.0) && near(new.height, 0.25) && near(new.width, 1.0));
    assert!(near(app.frame_of(SPECTRUM).y, 0.25));

    let mut app = App::window_mode();
    let new = add_from_menu(&mut app, SPECTRUM, [0.5, 0.9]);
    assert!(near(new.y, 0.25) && near(new.height, 0.25));

    let mut app = App::window_mode();
    let new = add_from_menu(&mut app, SPECTRUM, [0.95, 0.5]);
    assert!(near(new.x, 0.5) && near(new.width, 0.5) && near(new.height, 0.5));

    let mut app = App::window_mode();
    let new = add_from_menu(&mut app, SPECTRUM, [0.05, 0.5]);
    assert!(near(new.x, 0.0) && near(new.width, 0.5));
    assert!(near(app.frame_of(SPECTRUM).x, 0.5));
}

/// The windows' keys, the main one first.
fn keys(app: &mut App) -> Vec<WindowKey> {
    app.scene().windows.iter().map(|w| w.key).collect()
}

/// The main window's Meters and frames, with Pop-outs open.
fn main_panes(app: &mut App) -> Vec<(usize, Frame)> {
    let scene = app.scene();
    assert_eq!(scene.windows[0].key, WindowKey::Main);
    let meters = &scene.windows[0].meters;
    meters.iter().map(|m| (m.meter, m.frame)).collect()
}

#[test]
fn a_pane_pops_out_and_docks_back_where_it_was() {
    let mut app = App::window_mode();
    app.send(Event::WindowMoved(Rect {
        x: 200.0,
        y: 100.0,
        width: 1000.0,
        height: 600.0,
    }));
    let before = app.panes();
    app.send(Event::PopOut { meter: LOUDNESS });
    assert_eq!(
        keys(&mut app),
        [WindowKey::Main, WindowKey::PopOut(LOUDNESS)]
    );
    // Off its pane: a third across the window, half down.
    let pop_out = app.scene().windows[1].clone();
    let frame = pop_out.frame.unwrap();
    assert!(
        (frame.x - 573.3).abs() < 0.1 && near(frame.y, 440.0),
        "{frame:?}"
    );
    assert_eq!(pop_out.meters.len(), 1);
    // The Stereometer beside it fills its space.
    let panes = main_panes(&mut app);
    assert_eq!(
        panes.iter().map(|p| p.0).collect::<Vec<_>>(),
        [SPECTRUM, WAVEFORM, STEREOMETER]
    );
    assert!(near(panes[2].1.x, 1.0 / 3.0) && near(panes[2].1.width, 2.0 / 3.0));

    // It still hears the audio.
    app.feed(0.5);
    assert!(matches!(
        app.scene().windows[1].meters[0].state,
        MeterState::Live(MeterView::Loudness { .. })
    ));

    app.send(Event::SetPopOutOnTop {
        meter: LOUDNESS,
        on_top: true,
    });
    let moved = Rect {
        x: 20.0,
        y: 30.0,
        width: 300.0,
        height: 200.0,
    };
    app.send(Event::PopOutMoved {
        meter: LOUDNESS,
        frame: moved,
    });
    let pop_out = app.scene().windows[1].clone();
    assert!(pop_out.on_top);
    assert_eq!(pop_out.frame, Some(moved));

    app.send(Event::DockBack { meter: LOUDNESS });
    assert_eq!(app.panes(), before, "right where it was");
}

#[test]
fn the_window_keeps_its_last_pane() {
    let mut app = App::window_mode();
    for meter in [SPECTRUM, WAVEFORM, STEREOMETER, LOUDNESS] {
        app.send(Event::PopOut { meter });
    }
    let panes = main_panes(&mut app);
    assert_eq!(panes.len(), 1, "the last stays");
    let (last, frame) = panes[0];
    assert_eq!(last, LOUDNESS);
    assert!(near(frame.width, 1.0) && near(frame.height, 1.0));
    // Nor can it be removed while the others are out.
    app.send(Event::ClosePane { meter: LOUDNESS });
    assert_eq!(main_panes(&mut app).len(), 1);
}

#[test]
fn a_popped_out_pane_isnt_split_or_removed() {
    let mut app = App::window_mode();
    app.send(Event::PopOut { meter: SPECTRUM });
    let panes = main_panes(&mut app);
    app.send(Event::SplitPane {
        meter: SPECTRUM,
        direction: Direction::Stacked,
    });
    app.send(Event::AddMeter {
        meter: SPECTRUM,
        kind: MeterKind::Tuner,
    });
    app.send(Event::ClosePane { meter: SPECTRUM });
    assert_eq!(main_panes(&mut app), panes);
    assert_eq!(keys(&mut app).len(), 2);
}

#[test]
fn a_divider_still_drags_beside_a_popped_out_pane() {
    let mut app = App::window_mode();
    app.send(Event::PopOut { meter: WAVEFORM });
    // The Loudness Meter and Stereometer now share the whole lower half.
    let divider = app.scene().windows[0]
        .dividers
        .iter()
        .copied()
        .find(|d| d.direction == Direction::SideBySide)
        .unwrap();
    app.send(Event::MoveSplit {
        split: divider.split,
        at: 0.25,
    });
    let panes = main_panes(&mut app);
    assert_eq!(panes[1].0, LOUDNESS);
    assert!(near(panes[1].1.width, 0.25), "{panes:?}");
}

#[test]
fn each_mode_has_its_own_pop_outs() {
    let mut app = App::window_mode();
    app.send(Event::PopOut { meter: SPECTRUM });
    app.send(Event::SetMode(LayoutMode::Bar));
    assert_eq!(keys(&mut app), [WindowKey::Bar]);
    app.send(Event::SetMode(LayoutMode::Window));
    assert_eq!(
        keys(&mut app),
        [WindowKey::Main, WindowKey::PopOut(SPECTRUM)]
    );
}

#[test]
fn window_pop_outs_are_saved_and_kept_sane() {
    let mut window = dasmeter_core::WindowLayout::mixing();
    let frame = Rect {
        x: 10.0,
        y: 20.0,
        width: 480.0,
        height: 320.0,
    };
    // A file from before them reads as none.
    let old = toml::to_string(&window).unwrap();
    assert!(!old.contains("pop_outs"));
    assert!(window.pop_out(SPECTRUM, frame));
    let text = toml::to_string(&window).unwrap();
    let mut read: dasmeter_core::WindowLayout = toml::from_str(&text).unwrap();
    assert_eq!(read, window);

    // One without a pane, or listed twice, is dropped.
    read.pop_outs.push(read.pop_outs[0].clone());
    let mut stray = read.pop_outs[0].clone();
    stray.meter = 9;
    read.pop_outs.push(stray);
    read.sanitise();
    assert_eq!(read, window);
    // All panes out would leave the window empty.
    for meter in [WAVEFORM, STEREOMETER, LOUDNESS] {
        let mut out = read.pop_outs[0].clone();
        out.meter = meter;
        read.pop_outs.push(out);
    }
    read.sanitise();
    assert!(read.pop_outs.is_empty());
}

#[test]
fn a_pop_out_of_a_window_on_top_is_on_top_too() {
    let mut app = App::window_mode();
    app.send(Event::ToggleOnTop);
    app.send(Event::PopOut { meter: SPECTRUM });
    assert!(app.scene().windows[1].on_top, "else it opens hidden");
}

#[test]
fn pop_outs_go_on_top_and_off_with_their_window() {
    let mut app = App::window_mode();
    app.send(Event::PopOut { meter: SPECTRUM });
    assert!(app.scene().windows.iter().all(|w| !w.on_top));
    app.send(Event::ToggleOnTop);
    assert!(app.scene().windows.iter().all(|w| w.on_top));
    app.send(Event::ToggleOnTop);
    assert!(app.scene().windows.iter().all(|w| !w.on_top));
}
