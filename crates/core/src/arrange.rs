//! Arranging the Meters: while it's on (⌘Y, or Window ▸ Arrange Meters), a
//! Meter dragged onto another one of the same window moves there. In the Bar
//! it lands before or after that Meter; in Window mode it splits off the side
//! it's dropped on, or swaps places in the middle.

use std::time::Duration;

use crate::layout::{LayoutMode, Place, Side, WindowKey};
use crate::scene::{ArrangeScene, Frame};
use crate::{AppCore, Event};

/// Dropped within this much of a pane's middle (as a fraction of it, each
/// way), the two Meters swap places.
const SWAP_ZONE: f32 = 0.2;

/// Arranging, while it's on.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Arranging {
    /// The Meter being dragged.
    held: Option<usize>,
}

/// Where the dragged Meter would land.
struct Landing {
    onto: usize,
    place: Place,
    /// The part of the window it would take, to show it.
    frame: Frame,
}

impl AppCore {
    /// Whether the Meters are being arranged.
    pub fn arranging(&self) -> bool {
        self.arranging.is_some()
    }

    /// Whether a Meter is held right now.
    pub fn holds_meter(&self) -> bool {
        self.arranging.is_some_and(|a| a.held.is_some())
    }

    /// Switches arranging on or off; off drops nothing. Returns whether it changed.
    pub(crate) fn set_arranging(&mut self, on: bool) -> bool {
        if on == self.arranging() {
            return false;
        }
        self.arranging = on.then(Arranging::default);
        true
    }

    /// Lets go of a held Meter where it was (the layout under it changed).
    pub(crate) fn let_go(&mut self) {
        if let Some(arranging) = &mut self.arranging {
            arranging.held = None;
        }
    }

    /// The window whose Meters can be arranged: the Bar or the Window.
    fn arranged_window(&self) -> WindowKey {
        match self.mode {
            LayoutMode::Bar => WindowKey::Bar,
            LayoutMode::Window => WindowKey::Main,
        }
    }

    /// While arranging, the left button went down: picks up the Meter there.
    /// Returns false where Meters aren't arranged (a Pop-out).
    pub(crate) fn pick_up(&mut self, window: WindowKey, at: [f32; 2]) -> bool {
        if !self.arranging() || window != self.arranged_window() {
            return false;
        }
        let held = self.meter_at(window, at);
        self.arranging = Some(Arranging { held });
        self.pointer = Some((window, at));
        self.changed = true;
        true
    }

    /// While arranging, the left button went up: the held Meter moves to
    /// where it's let go. Returns false when none was held.
    pub(crate) fn drop_held(&mut self, window: WindowKey, at: [f32; 2], now: Duration) -> bool {
        let Some(meter) = self.arranging.as_mut().and_then(|a| a.held.take()) else {
            return false;
        };
        let landing = self.landing(meter, window, at);
        self.changed = true;
        if let Some(Landing { onto, place, .. }) = landing {
            self.handle(Event::MoveMeter { meter, onto, place }, now);
        }
        true
    }

    /// Where `meter` would land, let go at `at`: nowhere outside its window,
    /// or where it wouldn't move.
    fn landing(&self, meter: usize, window: WindowKey, at: [f32; 2]) -> Option<Landing> {
        if window != self.arranged_window() {
            return None;
        }
        let (onto, frame) = self
            .drawn_window(window)?
            .meters
            .iter()
            .find(|m| m.frame.locate(at).is_some())
            .map(|m| (m.meter, m.frame))?;
        let [u, v] = frame.locate(at)?;
        let place = match self.mode {
            LayoutMode::Bar if self.layout.edge.horizontal() => {
                Place::Beside(if u < 0.5 { Side::Left } else { Side::Right })
            }
            LayoutMode::Bar => Place::Beside(if v < 0.5 { Side::Above } else { Side::Below }),
            LayoutMode::Window if (u - 0.5).abs() < SWAP_ZONE && (v - 0.5).abs() < SWAP_ZONE => {
                Place::Swap
            }
            LayoutMode::Window => Place::Beside(Side::nearest([u, v])),
        };
        let moves = match self.mode {
            LayoutMode::Bar => self.layout.clone().move_meter(meter, onto, place),
            LayoutMode::Window => self.window.clone().move_meter(meter, onto, place),
        };
        moves.then(|| Landing {
            onto,
            place,
            frame: place.part_of(frame),
        })
    }

    /// Moves a Meter within the layout. Returns whether it moved.
    pub(crate) fn move_meter(&mut self, meter: usize, onto: usize, place: Place) -> bool {
        match self.mode {
            LayoutMode::Bar => self.layout.move_meter(meter, onto, place),
            LayoutMode::Window => self.window.move_meter(meter, onto, place),
        }
    }

    /// What the window `key` shows of the arranging.
    pub(crate) fn arrange_scene(&self, key: WindowKey) -> Option<ArrangeScene> {
        let arranging = self.arranging.filter(|_| key == self.arranged_window())?;
        let landing = arranging.held.and_then(|meter| {
            let (window, at) = self.pointer?;
            self.landing(meter, window, at)
        });
        Some(ArrangeScene {
            held: arranging.held,
            landing: landing.map(|l| l.frame),
        })
    }
}
