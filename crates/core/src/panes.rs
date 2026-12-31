//! Window mode: one ordinary window split into panes like a tiling editor,
//! one Meter per pane, as a split tree.

use crate::layout::{Place, PopOut, Rect, Side};
use crate::scene::Frame;

/// How a split divides its area.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum Direction {
    /// Two panes next to each other, a vertical divider between them.
    SideBySide,
    /// Two panes one above the other, a horizontal divider between them.
    Stacked,
}

/// Where a split sits in the tree: the turns from the root, first (0) or
/// second (1), lowest bit first.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct SplitId {
    pub bits: u32,
    pub depth: u8,
}

impl SplitId {
    const ROOT: SplitId = SplitId { bits: 0, depth: 0 };

    fn child(self, second: bool) -> SplitId {
        SplitId {
            bits: self.bits | (u32::from(second) << self.depth),
            depth: self.depth + 1,
        }
    }
}

/// The deepest a split tree goes (a [`SplitId`] holds 32 turns).
const MAX_DEPTH: u8 = 31;

/// The smallest share a pane keeps of its split.
pub const MIN_RATIO: f32 = 0.05;

/// A split tree: a pane showing a Meter, or two subtrees.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub enum Node {
    Pane(usize),
    Split {
        direction: Direction,
        /// The first subtree's share, 0–1.
        ratio: f32,
        first: Box<Node>,
        second: Box<Node>,
    },
}

/// A split's divider, for the shell to hit-test and drag.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Divider {
    pub split: SplitId,
    pub direction: Direction,
    /// The split's whole area, as fractions of the window.
    pub area: Frame,
    pub ratio: f32,
}

impl Node {
    pub(crate) fn split(direction: Direction, ratio: f32, first: Node, second: Node) -> Node {
        Node::Split {
            direction,
            ratio,
            first: Box::new(first),
            second: Box::new(second),
        }
    }

    /// The Meters in the tree's panes, first to last.
    pub fn meters(&self) -> Vec<usize> {
        let mut out = Vec::new();
        self.collect(&mut out);
        out
    }

    fn collect(&self, out: &mut Vec<usize>) {
        match self {
            Node::Pane(meter) => out.push(*meter),
            Node::Split { first, second, .. } => {
                first.collect(out);
                second.collect(out);
            }
        }
    }

    /// Each pane's Meter and frame, and each split's divider, inside `area`.
    /// Panes of `hidden` Meters are left out, their siblings filling their space.
    pub fn place(&self, area: Frame, hidden: &[usize]) -> (Vec<(usize, Frame)>, Vec<Divider>) {
        let mut panes = Vec::new();
        let mut dividers = Vec::new();
        self.place_into(area, SplitId::ROOT, hidden, &mut panes, &mut dividers);
        (panes, dividers)
    }

    /// Whether any pane is left without the `hidden` Meters'.
    fn shows_any(&self, hidden: &[usize]) -> bool {
        match self {
            Node::Pane(meter) => !hidden.contains(meter),
            Node::Split { first, second, .. } => {
                first.shows_any(hidden) || second.shows_any(hidden)
            }
        }
    }

    fn place_into(
        &self,
        area: Frame,
        id: SplitId,
        hidden: &[usize],
        panes: &mut Vec<(usize, Frame)>,
        dividers: &mut Vec<Divider>,
    ) {
        match self {
            Node::Pane(meter) if hidden.contains(meter) => {}
            Node::Pane(meter) => panes.push((*meter, area)),
            Node::Split {
                direction,
                ratio,
                first,
                second,
            } => {
                if !first.shows_any(hidden) {
                    second.place_into(area, id.child(true), hidden, panes, dividers);
                    return;
                }
                if !second.shows_any(hidden) {
                    first.place_into(area, id.child(false), hidden, panes, dividers);
                    return;
                }
                let (a, b) = match direction {
                    Direction::SideBySide => (
                        Frame {
                            width: area.width * ratio,
                            ..area
                        },
                        Frame {
                            x: area.x + area.width * ratio,
                            width: area.width * (1.0 - ratio),
                            ..area
                        },
                    ),
                    Direction::Stacked => (
                        Frame {
                            height: area.height * ratio,
                            ..area
                        },
                        Frame {
                            y: area.y + area.height * ratio,
                            height: area.height * (1.0 - ratio),
                            ..area
                        },
                    ),
                };
                dividers.push(Divider {
                    split: id,
                    direction: *direction,
                    area,
                    ratio: *ratio,
                });
                first.place_into(a, id.child(false), hidden, panes, dividers);
                second.place_into(b, id.child(true), hidden, panes, dividers);
            }
        }
    }

    fn depth_of(&self, meter: usize) -> Option<u8> {
        match self {
            Node::Pane(m) => (*m == meter).then_some(0),
            Node::Split { first, second, .. } => first
                .depth_of(meter)
                .or_else(|| second.depth_of(meter))
                .map(|d| d + 1),
        }
    }

    /// Splits the pane showing `meter`: it keeps the first half, `new` gets the second.
    pub fn split_pane(&mut self, meter: usize, direction: Direction, new: usize) -> bool {
        self.split_pane_beside(meter, direction, new, false)
    }

    /// Splits the pane showing `meter` in two, `new` in the first half
    /// (left or top) when `first`, else in the second.
    pub fn split_pane_beside(
        &mut self,
        meter: usize,
        direction: Direction,
        new: usize,
        first: bool,
    ) -> bool {
        if self.depth_of(meter).is_none_or(|d| d >= MAX_DEPTH) {
            return false;
        }
        self.split_inner(meter, direction, new, first)
    }

    fn split_inner(
        &mut self,
        meter: usize,
        direction: Direction,
        new: usize,
        new_first: bool,
    ) -> bool {
        match self {
            Node::Pane(m) if *m == meter => {
                let (a, b) = if new_first {
                    (new, meter)
                } else {
                    (meter, new)
                };
                *self = Node::split(direction, 0.5, Node::Pane(a), Node::Pane(b));
                true
            }
            Node::Pane(_) => false,
            Node::Split { first, second, .. } => {
                first.split_inner(meter, direction, new, new_first)
                    || second.split_inner(meter, direction, new, new_first)
            }
        }
    }

    /// Closes the pane showing `meter`; its sibling takes the split's place.
    /// The last pane stays.
    pub fn close_pane(&mut self, meter: usize) -> bool {
        match self {
            Node::Pane(_) => false,
            Node::Split { first, second, .. } => {
                let keep = if **first == Node::Pane(meter) {
                    Some(std::mem::replace(second.as_mut(), Node::Pane(0)))
                } else if **second == Node::Pane(meter) {
                    Some(std::mem::replace(first.as_mut(), Node::Pane(0)))
                } else {
                    None
                };
                match keep {
                    Some(sibling) => {
                        *self = sibling;
                        true
                    }
                    None => first.close_pane(meter) || second.close_pane(meter),
                }
            }
        }
    }

    /// Trades the panes of `a` and `b`.
    fn swap(&mut self, a: usize, b: usize) {
        match self {
            Node::Pane(m) if *m == a => *m = b,
            Node::Pane(m) if *m == b => *m = a,
            Node::Pane(_) => {}
            Node::Split { first, second, .. } => {
                first.swap(a, b);
                second.swap(a, b);
            }
        }
    }

    /// Whether `other` has the same panes in the same places, the splits'
    /// ratios aside.
    fn same_places(&self, other: &Node) -> bool {
        match (self, other) {
            (Node::Pane(a), Node::Pane(b)) => a == b,
            (
                Node::Split {
                    direction,
                    first,
                    second,
                    ..
                },
                Node::Split {
                    direction: other_direction,
                    first: other_first,
                    second: other_second,
                    ..
                },
            ) => {
                direction == other_direction
                    && first.same_places(other_first)
                    && second.same_places(other_second)
            }
            _ => false,
        }
    }

    /// Sets the ratio of the split at `id`, keeping each side at least [`MIN_RATIO`].
    pub fn set_ratio(&mut self, id: SplitId, ratio: f32) -> bool {
        if ratio.is_nan() {
            return false;
        }
        let mut node = self;
        for turn in 0..id.depth {
            let Node::Split { first, second, .. } = node else {
                return false;
            };
            node = if id.bits >> turn & 1 == 1 {
                second
            } else {
                first
            };
        }
        let Node::Split { ratio: r, .. } = node else {
            return false;
        };
        let ratio = ratio.clamp(MIN_RATIO, 1.0 - MIN_RATIO);
        if *r == ratio {
            return false;
        }
        *r = ratio;
        true
    }
}

/// Window mode's layout.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct WindowLayout {
    /// Where the window is, once placed or moved: relative to its display's
    /// top-left corner.
    pub frame: Option<Rect>,
    /// The display it was placed on; `None` for the main display.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub display: Option<crate::displays::DisplayRef>,
    pub on_top: bool,
    /// Every Meter of the layout. A popped-out one keeps its pane here,
    /// unseen, so docking back puts it right where it was.
    pub tree: Node,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub pop_outs: Vec<PopOut>,
}

impl WindowLayout {
    /// The spec's Mixing layout: the Spectrum on top; Waveform, Loudness Meter
    /// and Stereometer below. Meters are the default row's: Waveform 0,
    /// Spectrum 1, Stereometer 2, Loudness Meter 3.
    pub fn mixing() -> WindowLayout {
        let below = Node::split(
            Direction::SideBySide,
            1.0 / 3.0,
            Node::Pane(0),
            Node::split(Direction::SideBySide, 0.5, Node::Pane(3), Node::Pane(2)),
        );
        WindowLayout {
            frame: None,
            display: None,
            on_top: false,
            tree: Node::split(Direction::Stacked, 0.5, Node::Pane(1), below),
            pop_outs: Vec::new(),
        }
    }

    fn popped_out(&self) -> Vec<usize> {
        self.pop_outs.iter().map(|p| p.meter).collect()
    }

    /// Each pane in the window with its Meter and frame, and the dividers.
    pub fn place(&self, area: Frame) -> (Vec<(usize, Frame)>, Vec<Divider>) {
        self.tree.place(area, &self.popped_out())
    }

    /// Whether `meter` has a pane in the window itself.
    pub fn in_window(&self, meter: usize) -> bool {
        self.tree.meters().contains(&meter) && !self.popped_out().contains(&meter)
    }

    /// Whether `meter` can leave the window: it's in it, and not alone.
    fn can_leave(&self, meter: usize) -> bool {
        let mut hidden = self.popped_out();
        hidden.push(meter);
        self.in_window(meter) && self.tree.shows_any(&hidden)
    }

    /// Takes `meter` out of the window into a Pop-out at `frame`. The window
    /// keeps at least one Meter.
    pub fn pop_out(&mut self, meter: usize, frame: Rect) -> bool {
        if !self.can_leave(meter) {
            return false;
        }
        self.pop_outs.push(PopOut::new(meter, frame));
        true
    }

    /// Puts a Pop-out's Meter back into its pane.
    pub fn dock_back(&mut self, meter: usize) -> bool {
        let before = self.pop_outs.len();
        self.pop_outs.retain(|p| p.meter != meter);
        self.pop_outs.len() != before
    }

    /// Moves `meter`'s pane onto `onto`'s: into half of it on one side, or
    /// the two trade places. Both have to be in the window. Returns whether
    /// anything moved.
    pub fn move_meter(&mut self, meter: usize, onto: usize, place: Place) -> bool {
        if meter == onto || !self.in_window(meter) || !self.in_window(onto) {
            return false;
        }
        let mut tree = self.tree.clone();
        match place {
            Place::Swap => tree.swap(meter, onto),
            Place::Beside(side) => {
                let direction = match side {
                    Side::Left | Side::Right => Direction::SideBySide,
                    Side::Above | Side::Below => Direction::Stacked,
                };
                if !tree.close_pane(meter)
                    || !tree.split_pane_beside(onto, direction, meter, side.first())
                {
                    return false;
                }
            }
        }
        // Dropped back where it already is: its split keeps its ratio.
        if tree.same_places(&self.tree) {
            return false;
        }
        self.tree = tree;
        true
    }

    /// Closes the pane showing `meter`. The window keeps at least one.
    pub fn close_pane(&mut self, meter: usize) -> bool {
        self.can_leave(meter) && self.tree.close_pane(meter)
    }

    /// Drops Pop-outs that have no pane or are listed twice, and all of them
    /// if they'd leave the window empty.
    pub fn sanitise(&mut self) {
        let meters = self.tree.meters();
        let mut seen = Vec::new();
        self.pop_outs.retain(|p| {
            let keep = meters.contains(&p.meter) && !seen.contains(&p.meter);
            seen.push(p.meter);
            keep
        });
        if !self.tree.shows_any(&self.popped_out()) {
            self.pop_outs.clear();
        }
    }
}
