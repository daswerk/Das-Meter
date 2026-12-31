//! Bar mode: the Bar docked to a screen edge, its Meters' shares, Pop-outs,
//! the screen button and "Show over fullscreen apps".
//!
//! Sizes and positions are logical pixels with the origin at the top-left of
//! the main display, as winit gives them. The layout isn't saved yet; the
//! Presets ticket saves it.

use crate::displays::DisplayRef;
use crate::scene::Frame;

/// The operating system, for what the screen button offers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Platform {
    MacOs,
    Windows,
}

impl Platform {
    /// The platform this build runs on (Windows, or macOS for everything else).
    pub fn current() -> Platform {
        if cfg!(windows) {
            Platform::Windows
        } else {
            Platform::MacOs
        }
    }
}

/// A rectangle in logical pixels.
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

impl Rect {
    pub fn right(&self) -> f32 {
        self.x + self.width
    }

    pub fn bottom(&self) -> f32 {
        self.y + self.height
    }

    /// This rectangle moved (and shrunk if it must) to lie inside `bounds`.
    pub fn clamped_to(self, bounds: Rect) -> Rect {
        let width = self.width.min(bounds.width);
        let height = self.height.min(bounds.height);
        Rect {
            x: self.x.clamp(bounds.x, bounds.right() - width),
            y: self.y.clamp(bounds.y, bounds.bottom() - height),
            width,
            height,
        }
    }
}

/// A display: its whole area, and the part windows may use (without the menu
/// bar, Dock or taskbar).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Display {
    pub frame: Rect,
    pub usable: Rect,
}

/// The screen edge the Bar docks to.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
pub enum Edge {
    Top,
    #[default]
    Bottom,
    Left,
    Right,
}

impl Edge {
    pub const ALL: [Edge; 4] = [Edge::Top, Edge::Bottom, Edge::Left, Edge::Right];

    /// Whether the Bar lies along this edge horizontally, Meters side by side.
    pub fn horizontal(self) -> bool {
        matches!(self, Edge::Top | Edge::Bottom)
    }
}

/// How the Bar sits with other windows: the Bar's screen button.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
pub enum ScreenMode {
    /// Windows only: an AppBar, so maximised windows make room.
    ReserveSpace,
    /// Floats over other windows.
    FloatOnTop,
    /// An ordinary window. The default: staying on top is the user's choice.
    #[default]
    NormalWindow,
}

impl ScreenMode {
    /// What one press of the screen button switches to. macOS can't reserve
    /// screen space, so it only toggles Float on top and Normal window.
    pub fn next(self, platform: Platform) -> ScreenMode {
        match (self, platform) {
            (ScreenMode::ReserveSpace, _) => ScreenMode::FloatOnTop,
            (ScreenMode::FloatOnTop, _) => ScreenMode::NormalWindow,
            (ScreenMode::NormalWindow, Platform::Windows) => ScreenMode::ReserveSpace,
            (ScreenMode::NormalWindow, Platform::MacOs) => ScreenMode::FloatOnTop,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            ScreenMode::ReserveSpace => "Reserve space",
            ScreenMode::FloatOnTop => "Float on top",
            ScreenMode::NormalWindow => "Normal window",
        }
    }
}

/// What the screen button's hover says on macOS.
pub const NO_RESERVE_SPACE_ON_MACOS: &str =
    "macOS doesn't let apps reserve screen space, so the Bar floats on top instead.";

/// Which window something happens in.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum WindowKey {
    Bar,
    /// The Pop-out showing this Meter.
    PopOut(usize),
    /// Window mode's window.
    Main,
}

/// How the Meters are laid out.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
pub enum LayoutMode {
    /// A strip docked to a screen edge. The default.
    #[default]
    Bar,
    /// One ordinary window split into panes.
    Window,
}

/// One end of the Bar: left or top (`Start`), right or bottom (`End`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BarEnd {
    Start,
    End,
}

/// A side of a Meter.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Side {
    Left,
    Right,
    Above,
    Below,
}

impl Side {
    /// The side nearest to a point in a Meter (fractions of it).
    pub fn nearest([u, v]: [f32; 2]) -> Side {
        [
            (u, Side::Left),
            (1.0 - u, Side::Right),
            (v, Side::Above),
            (1.0 - v, Side::Below),
        ]
        .into_iter()
        .min_by(|a, b| a.0.total_cmp(&b.0))
        .map_or(Side::Right, |(_, side)| side)
    }

    /// Whether it comes first: left or above.
    pub fn first(self) -> bool {
        matches!(self, Side::Left | Side::Above)
    }
}

/// Where a Meter dragged onto another one goes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Place {
    /// Next to it, on this side.
    Beside(Side),
    /// The two trade places (Window mode).
    Swap,
}

impl Place {
    /// The part of `frame` a Meter dropped there takes.
    pub fn part_of(self, frame: Frame) -> Frame {
        let (half_width, half_height) = (frame.width / 2.0, frame.height / 2.0);
        match self {
            Place::Swap => frame,
            Place::Beside(Side::Left) => Frame {
                width: half_width,
                ..frame
            },
            Place::Beside(Side::Right) => Frame {
                x: frame.x + half_width,
                width: half_width,
                ..frame
            },
            Place::Beside(Side::Above) => Frame {
                height: half_height,
                ..frame
            },
            Place::Beside(Side::Below) => Frame {
                y: frame.y + half_height,
                height: half_height,
                ..frame
            },
        }
    }
}

/// The shortest Bar, in logical px.
pub const MIN_LENGTH: f32 = 300.0;

/// The Bar's default thickness.
pub const DEFAULT_THICKNESS: f32 = 180.0;
/// The thinnest Bar.
pub const MIN_THICKNESS: f32 = 60.0;
/// The smallest share a Meter in the Bar keeps.
pub const MIN_SHARE: f32 = 0.05;
/// A new Pop-out's size.
pub const POP_OUT_SIZE: (f32, f32) = (480.0, 320.0);
/// The smallest Pop-out.
pub const MIN_POP_OUT: (f32, f32) = (160.0, 120.0);

/// A Meter in its own window, taken out of the Bar or of Window mode's window.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct PopOut {
    pub meter: usize,
    /// Relative to its display's top-left corner.
    pub frame: Rect,
    pub on_top: bool,
    /// The display it was placed on; `None` for the main display.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub display: Option<DisplayRef>,
    /// The Meters before it in the Bar when it popped out (other Pop-outs'
    /// places included), so it docks back after them. `None` in Window mode,
    /// where its pane waits for it, and in Presets from before 0.1.3.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub after: Option<Vec<usize>>,
}

impl PopOut {
    /// On the main display, not on top.
    pub fn new(meter: usize, frame: Rect) -> PopOut {
        PopOut {
            meter,
            frame,
            on_top: false,
            display: None,
            after: None,
        }
    }
}

/// Bar mode's layout.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct BarLayout {
    pub edge: Edge,
    /// Logical pixels across the Bar, before the cap to a third of the display.
    pub thickness: f32,
    /// Where the Bar starts and ends along its edge, as fractions of the
    /// usable edge (0 to 1: left to right, or top to bottom). Default the whole edge.
    pub span: (f32, f32),
    pub screen: ScreenMode,
    pub show_over_fullscreen: bool,
    /// The Meters in the Bar, in order, each with its share of the Bar's length.
    /// Shares add up to 1.
    pub meters: Vec<(usize, f32)>,
    pub pop_outs: Vec<PopOut>,
    /// The display the Bar docks on; `None` for the main display.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub display: Option<DisplayRef>,
    /// Where the Bar was dragged to (⌘-drag), relative to the display's
    /// top-left (not its usable area, which shifts when the Bar stops
    /// reserving space): the corner on its edge's side (top-left, or the bottom
    /// or right for a Bar of that edge), so resizing from its inner edge
    /// leaves that side put. `None` while it docks to its edge.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub moved: Option<(f32, f32)>,
}

impl BarLayout {
    /// All `count` Meters in the Bar with equal shares, at the bottom edge.
    pub fn new(count: usize) -> BarLayout {
        let share = 1.0 / count.max(1) as f32;
        BarLayout {
            edge: Edge::Bottom,
            thickness: DEFAULT_THICKNESS,
            span: (0.0, 1.0),
            screen: ScreenMode::default(),
            show_over_fullscreen: false,
            meters: (0..count).map(|meter| (meter, share)).collect(),
            pop_outs: Vec::new(),
            display: None,
            moved: None,
        }
    }

    /// The thickness shown on `display`: at most a third of the display across the Bar.
    pub fn thickness_on(&self, display: &Display) -> f32 {
        let across = if self.edge.horizontal() {
            display.frame.height
        } else {
            display.frame.width
        };
        self.thickness
            .min(across / 3.0)
            .max(MIN_THICKNESS.min(across / 3.0))
    }

    /// Where the Bar sits on `display`: along its edge, inside the usable area.
    pub fn frame_on(&self, display: &Display) -> Rect {
        let u = display.usable;
        let (start, end) = self.span;
        let u = if self.edge.horizontal() {
            Rect {
                x: u.x + start * u.width,
                width: (end - start) * u.width,
                ..u
            }
        } else {
            Rect {
                y: u.y + start * u.height,
                height: (end - start) * u.height,
                ..u
            }
        };
        let t = self.thickness_on(display);
        let docked = self.docked(u, t);
        let Some((x, y)) = self.moved else {
            return docked;
        };
        // Moved: the same size wherever it was put, kept clear of the menu
        // bar and Dock.
        let (f, origin) = (display.usable, display.frame);
        let (mut x, mut y) = (origin.x + x, origin.y + y);
        match self.edge {
            Edge::Bottom => y -= docked.height,
            Edge::Right => x -= docked.width,
            Edge::Top | Edge::Left => {}
        }
        Rect {
            x: x.clamp(f.x, (f.right() - docked.width).max(f.x)),
            y: y.clamp(f.y, (f.bottom() - docked.height).max(f.y)),
            ..docked
        }
    }

    /// Moves the Bar off its edge so its top-left corner is at `to` on
    /// screen (logical px), kept on `display`.
    pub fn move_to(&mut self, to: [f32; 2], display: &Display) -> bool {
        if to.iter().any(|v| !v.is_finite()) {
            return false;
        }
        let u = display.frame;
        let mut moved = self.clone();
        moved.moved = Some((0.0, 0.0));
        let size = moved.frame_on(display);
        let anchor = |frame: Rect| match self.edge {
            Edge::Top | Edge::Left => (frame.x - u.x, frame.y - u.y),
            Edge::Bottom => (frame.x - u.x, frame.bottom() - u.y),
            Edge::Right => (frame.right() - u.x, frame.y - u.y),
        };
        moved.moved = Some(anchor(Rect {
            x: to[0],
            y: to[1],
            ..size
        }));
        // Stored as it shows, kept on the display, so the next drag doesn't jump.
        let at = Some(anchor(moved.frame_on(display)));
        if at == self.moved {
            return false;
        }
        self.moved = at;
        true
    }

    /// The Bar along its edge in `u` (the usable area, cut to its span), `t` thick.
    fn docked(&self, u: Rect, t: f32) -> Rect {
        match self.edge {
            Edge::Top => Rect { height: t, ..u },
            Edge::Bottom => Rect {
                y: u.bottom() - t,
                height: t,
                ..u
            },
            Edge::Left => Rect { width: t, ..u },
            Edge::Right => Rect {
                x: u.right() - t,
                width: t,
                ..u
            },
        }
    }

    /// Moves one end of the Bar to `at` logical px along its edge (x for a top
    /// or bottom Bar, y for a side one), keeping it at least [`MIN_LENGTH`] long.
    pub fn move_end(&mut self, end: BarEnd, at: f32, display: &Display) -> bool {
        let u = display.usable;
        let (origin, length) = if self.edge.horizontal() {
            (u.x, u.width)
        } else {
            (u.y, u.height)
        };
        if at.is_nan() || length <= 0.0 {
            return false;
        }
        let min = (MIN_LENGTH / length).min(1.0);
        if self.moved.is_some() {
            return self.move_moved_end(end, at, display, min);
        }
        let fraction = ((at - origin) / length).clamp(0.0, 1.0);
        let (mut start, mut end_at) = self.span;
        match end {
            BarEnd::Start => start = fraction.min(end_at - min).max(0.0),
            BarEnd::End => end_at = fraction.max(start + min).min(1.0),
        }
        if (start, end_at) == self.span {
            return false;
        }
        self.span = (start, end_at);
        true
    }

    /// Moves one end of a moved Bar to `at` along it, the other end put.
    fn move_moved_end(&mut self, end: BarEnd, at: f32, display: &Display, min: f32) -> bool {
        let frame = self.frame_on(display);
        let horizontal = self.edge.horizontal();
        let (length, first, last) = if horizontal {
            (display.usable.width, frame.x, frame.right())
        } else {
            (display.usable.height, frame.y, frame.bottom())
        };
        let (first, last) = match end {
            BarEnd::Start => (at.min(last - min * length).max(last - length), last),
            BarEnd::End => (first, at.max(first + min * length).min(first + length)),
        };
        // Kept from where it started along its edge, for when it docks again.
        let share = (last - first) / length;
        let start = self.span.0.min(1.0 - share).max(0.0);
        let span = (start, start + share);
        if span == self.span && first == if horizontal { frame.x } else { frame.y } {
            return false;
        }
        self.span = span;
        let (x, y) = self.moved.unwrap_or_default();
        let u = display.frame;
        // The corner on the start side moves with the start end.
        self.moved = Some(if horizontal {
            (first - u.x, y)
        } else {
            (x, first - u.y)
        });
        true
    }

    /// Scales the shares to add up to 1.
    fn normalise(&mut self) {
        let total: f32 = self.meters.iter().map(|(_, share)| share).sum();
        if total > 0.0 {
            for (_, share) in &mut self.meters {
                *share /= total;
            }
        }
    }

    /// Moves the divider after the Bar's `divider`-th Meter to `at` (0–1 along
    /// the Bar), keeping every Meter at least [`MIN_SHARE`].
    pub fn move_divider(&mut self, divider: usize, at: f32) -> bool {
        if divider + 1 >= self.meters.len() || at.is_nan() {
            return false;
        }
        let start: f32 = self.meters[..divider].iter().map(|(_, s)| s).sum();
        let pair = self.meters[divider].1 + self.meters[divider + 1].1;
        let first = (at - start).clamp(MIN_SHARE, (pair - MIN_SHARE).max(MIN_SHARE));
        if (first - self.meters[divider].1).abs() < f32::EPSILON {
            return false;
        }
        self.meters[divider].1 = first;
        self.meters[divider + 1].1 = pair - first;
        true
    }

    /// Takes `meter` out of the Bar into a Pop-out at `frame`. The Bar keeps at
    /// least one Meter.
    pub fn pop_out(&mut self, meter: usize, frame: Rect) -> bool {
        let Some(index) = self.meters.iter().position(|(m, _)| *m == meter) else {
            return false;
        };
        if self.meters.len() == 1 {
            return false;
        }
        let after = self
            .whole_order()
            .into_iter()
            .take_while(|m| *m != meter)
            .collect();
        self.meters.remove(index);
        self.normalise();
        self.pop_outs.push(PopOut {
            after: Some(after),
            ..PopOut::new(meter, frame)
        });
        true
    }

    /// Where a Pop-out goes in `order`: after the last of the Meters it came
    /// after. One saved without them goes by its number.
    fn place_of(pop_out: &PopOut, order: &[usize]) -> usize {
        match &pop_out.after {
            Some(after) => order
                .iter()
                .rposition(|m| after.contains(m))
                .map_or(0, |i| i + 1),
            None => order
                .iter()
                .position(|m| *m > pop_out.meter)
                .unwrap_or(order.len()),
        }
    }

    /// The Bar's Meters in order, with the Pop-outs where they'd dock back.
    fn whole_order(&self) -> Vec<usize> {
        let mut order: Vec<usize> = self.meters.iter().map(|(m, _)| *m).collect();
        for pop_out in &self.pop_outs {
            order.insert(BarLayout::place_of(pop_out, &order), pop_out.meter);
        }
        order
    }

    /// Moves `meter` next to `onto`, keeping both their shares. Returns
    /// whether that changed anything (the Bar has no swapping).
    pub fn move_meter(&mut self, meter: usize, onto: usize, place: Place) -> bool {
        let Place::Beside(side) = place else {
            return false;
        };
        let at = |meters: &[(usize, f32)], meter| meters.iter().position(|(m, _)| *m == meter);
        let (Some(from), Some(_)) = (at(&self.meters, meter), at(&self.meters, onto)) else {
            return false;
        };
        if meter == onto {
            return false;
        }
        let mut meters = self.meters.clone();
        let moved = meters.remove(from);
        let Some(target) = at(&meters, onto) else {
            return false;
        };
        meters.insert(if side.first() { target } else { target + 1 }, moved);
        if meters == self.meters {
            return false;
        }
        self.meters = meters;
        true
    }

    /// Puts a Pop-out's Meter back into the Bar, where it was.
    pub fn dock_back(&mut self, meter: usize) -> bool {
        let Some(index) = self.pop_outs.iter().position(|p| p.meter == meter) else {
            return false;
        };
        let pop_out = self.pop_outs.remove(index);
        let share = 1.0 / (self.meters.len() + 1) as f32;
        for (_, s) in &mut self.meters {
            *s *= 1.0 - share;
        }
        let order: Vec<usize> = self.meters.iter().map(|(m, _)| *m).collect();
        let at = BarLayout::place_of(&pop_out, &order);
        self.meters.insert(at, (meter, share));
        true
    }

    /// Puts `new` into the Bar right after `after`, sharing its space half and half.
    pub fn add_after(&mut self, after: usize, new: usize) -> bool {
        self.add_beside(after, new, false)
    }

    /// Puts `new` into the Bar next to `beside`, before or after it, sharing
    /// its space half and half.
    pub fn add_beside(&mut self, beside: usize, new: usize, before: bool) -> bool {
        let Some(index) = self.meters.iter().position(|(m, _)| *m == beside) else {
            return false;
        };
        if self.meters.iter().any(|(m, _)| *m == new) {
            return false;
        }
        let half = self.meters[index].1 / 2.0;
        self.meters[index].1 = half;
        let at = if before { index } else { index + 1 };
        self.meters.insert(at, (new, half));
        true
    }

    /// Takes `meter` out of the Bar; the others share its space. The Bar
    /// keeps at least one Meter.
    pub fn remove(&mut self, meter: usize) -> bool {
        let Some(index) = self.meters.iter().position(|(m, _)| *m == meter) else {
            return false;
        };
        if self.meters.len() == 1 {
            return false;
        }
        self.meters.remove(index);
        self.normalise();
        true
    }
}
