//! Arranging the Meters by dragging them, in the Bar and in the Window.

use std::time::Duration;

use dasmeter_core::{
    AppCore, Display, Event, Frame, LayoutMode, MeterKind, MeterState, MeterView, Rect, Scene,
    WindowKey, WindowScene,
};

const WAVEFORM: usize = 0;
const SPECTRUM: usize = 1;
const STEREOMETER: usize = 2;
const LOUDNESS: usize = 3;

struct App {
    core: AppCore,
    now: Duration,
}

impl App {
    fn new(mode: LayoutMode) -> App {
        let mut app = App {
            core: AppCore::new(),
            now: Duration::ZERO,
        };
        let screen = Rect {
            x: 0.0,
            y: 0.0,
            width: 1600.0,
            height: 1000.0,
        };
        app.send(Event::Display(Display {
            frame: screen,
            usable: screen,
        }));
        app.send(Event::StartListening);
        app.send(Event::CaptureStarted {
            sample_rate: 48_000,
        });
        app.send(Event::SetMode(mode));
        app.scene();
        app
    }

    fn send(&mut self, event: Event) {
        self.core.handle(event, self.now);
    }

    fn scene(&mut self) -> &Scene {
        self.now += Duration::from_millis(40);
        self.core.decide(self.now);
        self.core.scene().unwrap()
    }

    fn window(&mut self) -> WindowScene {
        self.scene().windows[0].clone()
    }

    fn key(&mut self) -> WindowKey {
        self.window().key
    }

    fn frame_of(&mut self, meter: usize) -> Frame {
        let window = self.window();
        let scene = window.meters.iter().find(|m| m.meter == meter);
        scene.unwrap().frame
    }

    /// The Meters in the first window, left to right and top to bottom.
    fn order(&mut self) -> Vec<usize> {
        self.window().meters.iter().map(|m| m.meter).collect()
    }

    /// `at` (fractions of the Meter) as a point of the window.
    fn point(&mut self, meter: usize, [u, v]: [f32; 2]) -> [f32; 2] {
        let f = self.frame_of(meter);
        [f.x + u * f.width, f.y + v * f.height]
    }

    /// Presses on the middle of `meter` and moves to `at` of `onto`.
    fn drag(&mut self, meter: usize, onto: usize, at: [f32; 2]) -> [f32; 2] {
        let window = self.key();
        let from = self.point(meter, [0.5, 0.5]);
        self.send(Event::Pointer(Some((window, from))));
        self.send(Event::Click { window, at: from });
        let to = self.point(onto, at);
        self.send(Event::Pointer(Some((window, to))));
        to
    }

    fn drag_and_drop(&mut self, meter: usize, onto: usize, at: [f32; 2]) {
        let to = self.drag(meter, onto, at);
        let window = self.key();
        self.send(Event::Release { window, at: to });
    }
}

fn near(a: f32, b: f32) -> bool {
    (a - b).abs() < 1e-4
}

#[test]
fn in_the_bar_a_meter_lands_before_or_after_the_one_its_dropped_on() {
    let mut app = App::new(LayoutMode::Bar);
    app.send(Event::MoveDivider {
        divider: 0,
        at: 0.4,
    });
    app.send(Event::SetArranging(true));
    app.drag_and_drop(WAVEFORM, LOUDNESS, [0.9, 0.5]);
    assert_eq!(app.order(), [SPECTRUM, STEREOMETER, LOUDNESS, WAVEFORM]);
    // It takes its width along.
    assert!(near(app.frame_of(WAVEFORM).width, 0.4));
    app.drag_and_drop(WAVEFORM, SPECTRUM, [0.1, 0.5]);
    assert_eq!(app.order(), [WAVEFORM, SPECTRUM, STEREOMETER, LOUDNESS]);
}

#[test]
fn in_the_window_a_meter_splits_off_the_side_its_dropped_on() {
    let mut app = App::new(LayoutMode::Window);
    app.send(Event::SetArranging(true));
    // The Loudness Meter from the bottom row to the right of the Spectrum.
    app.drag_and_drop(LOUDNESS, SPECTRUM, [0.95, 0.5]);
    let (spectrum, loudness) = (app.frame_of(SPECTRUM), app.frame_of(LOUDNESS));
    assert!(near(loudness.x, 0.5) && near(loudness.y, 0.0) && near(loudness.width, 0.5));
    assert!(near(spectrum.width, 0.5));
    // Its old place went to its neighbours.
    let below = app.frame_of(WAVEFORM).width + app.frame_of(STEREOMETER).width;
    assert!(near(below, 1.0));
    app.drag_and_drop(LOUDNESS, WAVEFORM, [0.5, 0.05]);
    let (waveform, loudness) = (app.frame_of(WAVEFORM), app.frame_of(LOUDNESS));
    assert!(near(loudness.y + loudness.height, waveform.y) && near(loudness.x, waveform.x));
}

#[test]
fn dropped_in_the_middle_two_meters_swap_places() {
    let mut app = App::new(LayoutMode::Window);
    let (spectrum, waveform) = (app.frame_of(SPECTRUM), app.frame_of(WAVEFORM));
    app.send(Event::SetArranging(true));
    app.drag_and_drop(SPECTRUM, WAVEFORM, [0.5, 0.5]);
    assert_eq!(app.frame_of(WAVEFORM), spectrum);
    assert_eq!(app.frame_of(SPECTRUM), waveform);
}

#[test]
fn while_dragging_the_scene_shows_where_it_would_land() {
    let mut app = App::new(LayoutMode::Window);
    assert_eq!(app.window().arrange, None);
    app.send(Event::SetArranging(true));
    app.drag(LOUDNESS, SPECTRUM, [0.95, 0.5]);
    let arrange = app.window().arrange.unwrap();
    assert_eq!(arrange.held, Some(LOUDNESS));
    let landing = arrange.landing.unwrap();
    assert!(near(landing.x, 0.5) && near(landing.width, 0.5) && near(landing.height, 0.5));
    // Over itself it wouldn't move.
    let window = app.key();
    let home = app.point(LOUDNESS, [0.1, 0.5]);
    app.send(Event::Pointer(Some((window, home))));
    assert_eq!(app.window().arrange.unwrap().landing, None);
}

#[test]
fn let_go_outside_or_where_it_was_nothing_moves() {
    let mut app = App::new(LayoutMode::Bar);
    app.send(Event::SetArranging(true));
    let window = app.key();
    let before = app.order();
    app.drag(WAVEFORM, LOUDNESS, [0.9, 0.5]);
    app.send(Event::Release {
        window,
        at: [-1.0, -1.0],
    });
    assert_eq!(app.order(), before);
    assert!(!app.core.holds_meter());
    // Just before its right neighbour is where it already is.
    app.drag_and_drop(WAVEFORM, SPECTRUM, [0.1, 0.5]);
    assert_eq!(app.order(), before);
}

#[test]
fn next_to_its_neighbour_already_a_pane_keeps_its_size() {
    let mut app = App::new(LayoutMode::Window);
    // Loudness and Stereometer share a split; drag its divider.
    let divider = app
        .window()
        .dividers
        .into_iter()
        .max_by(|a, b| a.area.x.total_cmp(&b.area.x))
        .unwrap();
    app.send(Event::MoveSplit {
        split: divider.split,
        at: 0.5,
    });
    let before = app.frame_of(LOUDNESS);
    app.send(Event::SetArranging(true));
    app.drag_and_drop(LOUDNESS, STEREOMETER, [0.05, 0.5]);
    assert_eq!(app.frame_of(LOUDNESS), before);
}

#[test]
fn without_arranging_a_drag_moves_no_meter() {
    let mut app = App::new(LayoutMode::Bar);
    let before = app.order();
    app.drag_and_drop(WAVEFORM, LOUDNESS, [0.9, 0.5]);
    assert_eq!(app.order(), before);
}

#[test]
fn while_arranging_a_spectrum_doesnt_zoom_or_read_out_the_pointer() {
    let mut app = App::new(LayoutMode::Bar);
    app.send(Event::SetArranging(true));
    app.drag(SPECTRUM, SPECTRUM, [0.9, 0.1]);
    let window = app.window();
    let spectrum = window.meters.iter().find(|m| m.meter == SPECTRUM).unwrap();
    let MeterState::Live(MeterView::Spectrum {
        cursor, selecting, ..
    }) = &spectrum.state
    else {
        panic!("not a live Spectrum");
    };
    assert_eq!((cursor, selecting), (&None, &None));
}

#[test]
fn a_move_is_undone_in_one_step() {
    let mut app = App::new(LayoutMode::Bar);
    app.send(Event::PresetFiles {
        files: &[],
        settings: None,
    });
    let before = app.order();
    assert!(before.len() > 1);
    app.send(Event::SetArranging(true));
    app.drag_and_drop(before[0], *before.last().unwrap(), [0.9, 0.9]);
    let after = app.order();
    assert_ne!(after, before);
    app.send(Event::Undo);
    assert_eq!(app.order(), before);
    app.send(Event::Redo);
    assert_eq!(app.order(), after);
}

#[test]
fn quick_moves_are_undone_one_by_one() {
    let mut app = App::new(LayoutMode::Bar);
    app.send(Event::PresetFiles {
        files: &[],
        settings: None,
    });
    let before = app.order();
    app.send(Event::SetArranging(true));
    let last = *before.last().unwrap();
    app.drag_and_drop(before[0], last, [0.9, 0.9]);
    let first = app.order();
    app.drag_and_drop(before[1], last, [0.9, 0.9]);
    assert_ne!(app.order(), first);
    app.send(Event::Undo);
    assert_eq!(app.order(), first);
    app.send(Event::Undo);
    assert_eq!(app.order(), before);
}

#[test]
fn a_meter_docks_back_before_one_added_in_place_of_a_removed_one() {
    let mut app = App::new(LayoutMode::Bar);
    let add = |app: &mut App, meter| {
        app.send(Event::AddMeter {
            meter,
            kind: MeterKind::Tuner,
        });
    };
    add(&mut app, SPECTRUM);
    let added = app.order()[2];
    app.send(Event::PopOut { meter: STEREOMETER });
    app.send(Event::RemoveFromBar { meter: added });
    // Takes the removed one's number.
    add(&mut app, LOUDNESS);
    assert_eq!(app.order(), [WAVEFORM, SPECTRUM, LOUDNESS, added]);
    app.send(Event::DockBack { meter: STEREOMETER });
    let order = [WAVEFORM, SPECTRUM, STEREOMETER, LOUDNESS, added];
    assert_eq!(app.order(), order);
}

#[test]
fn a_moved_meter_docks_back_where_it_was_moved_to() {
    let mut app = App::new(LayoutMode::Bar);
    app.send(Event::SetArranging(true));
    app.drag_and_drop(WAVEFORM, STEREOMETER, [0.9, 0.5]);
    app.send(Event::SetArranging(false));
    let order = [SPECTRUM, STEREOMETER, WAVEFORM, LOUDNESS];
    assert_eq!(app.order(), order);
    // Popped out in any order and docked back in any order.
    for out in [[STEREOMETER, WAVEFORM], [WAVEFORM, STEREOMETER]] {
        for back in [[STEREOMETER, WAVEFORM], [WAVEFORM, STEREOMETER]] {
            for meter in out {
                app.send(Event::PopOut { meter });
            }
            for meter in back {
                app.send(Event::DockBack { meter });
            }
            assert_eq!(app.order(), order, "out {out:?}, back {back:?}");
        }
    }
}

#[test]
fn switching_the_mode_lets_go_of_the_meter() {
    let mut app = App::new(LayoutMode::Bar);
    app.send(Event::SetArranging(true));
    app.drag(WAVEFORM, LOUDNESS, [0.9, 0.5]);
    app.send(Event::SetMode(LayoutMode::Window));
    assert!(app.core.arranging());
    assert!(!app.core.holds_meter());
}
