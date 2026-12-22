//! What stands for folded panes: the handle on the line where they went, what
//! it says, where it takes the pointer and when it lights.
//!
//! One look for every fold on every painter, as the trader picked it (option 2
//! of the mock). A fold costs no width: its line is the divider the open
//! neighbours already share, and nothing at the canvas's edge. The handle is
//! painted over the panes, centred on that line and wholly inside the canvas,
//! so it never moves layout.

use super::metrics::{CANVAS_DIVIDER_PX, COLLAPSED_HIT_PX};
use super::presets::PaneKind;
use super::state::CanvasState;
use super::tree::{CanvasRect, PaneSlot};

/// The handle, thick across its line by long along it: at rest, under the
/// pointer, and with a count of the panes behind it.
pub const HANDLE_PX: (f32, f32) = (4.0, 36.0);
pub const HANDLE_LIT_PX: (f32, f32) = (6.0, 52.0);
pub const HANDLE_COUNT_PX: (f32, f32) = (14.0, 36.0);
/// The outline around the handle, outside its fill.
pub const HANDLE_OUTLINE_PX: f32 = 1.0;
/// What an upright line leaves at each end to the neighbours' headers and
/// layout strips, whose buttons keep their presses.
const PRESS_CLEAR_PX: f32 = 56.0;
/// Between two handles on one line.
const HANDLES_GAP_PX: f32 = 4.0;

/// Whether a handle lights this frame, one rule for every painter: while the
/// pointer is on its press area (`hovered`), and while a drag it began is held
/// (`pressed_on_it` with `dragging`), never while a drag that began anywhere
/// else is under way.
#[must_use]
pub const fn rail_lit(hovered: bool, pressed_on_it: bool, dragging: bool) -> bool {
    if dragging { pressed_on_it } else { hovered }
}

/// What is folded behind one handle.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct RailHolds {
    pub charts: usize,
    pub flow: bool,
}

impl RailHolds {
    /// The panes of these kinds.
    pub fn of(kinds: impl IntoIterator<Item = PaneKind>) -> Self {
        kinds.into_iter().fold(Self::default(), |held, kind| Self {
            charts: held.charts + usize::from(kind == PaneKind::Time),
            flow: held.flow || kind == PaneKind::Flow,
        })
    }

    /// How many panes it holds.
    #[must_use]
    pub const fn panes(self) -> usize {
        self.charts + self.flow as usize
    }

    /// What the handle says on hover and in its scene entry: the panes by
    /// `names`, their strips' own, else by count, then how to open them.
    #[must_use]
    pub fn words(self, names: &[String]) -> String {
        let what = match self.panes() {
            n if n > 0 && names.len() == n => names.join(", "),
            1 if self.flow => "Order flow".to_owned(),
            1 => "1 chart".to_owned(),
            n if self.flow => format!("{n} panes"),
            n => format!("{n} charts"),
        };
        format!("{what} · click or drag to open")
    }
}

/// A handle as drawn: its fill, that fill's corner radius, and the count it
/// writes when more than one pane is behind it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RailHandle {
    pub rect: CanvasRect,
    pub radius: f32,
    pub count: Option<usize>,
    pub lit: bool,
}

/// The line one or more folded neighbours left, shared by one handle.
#[derive(Clone, Debug, PartialEq)]
pub struct Rail {
    /// Every pane folded behind it, in reading order.
    pub slots: Vec<PaneSlot>,
    pub holds: RailHolds,
    /// The line, as thick as a divider.
    pub line: CanvasRect,
    /// Folded top to bottom: the line runs left to right.
    pub flat: bool,
    /// Whether a pane stands before it and after it across the line: the
    /// sides a press reaches into, and with both, a divider worth painting.
    pub reach: [bool; 2],
}

impl Rail {
    /// What `holds` left on `canvas`'s right edge (`far`) or its left one.
    #[must_use]
    pub fn at_edge(canvas: CanvasRect, far: bool, holds: RailHolds) -> Self {
        let at = if far { canvas.right() } else { canvas.x };
        Self {
            slots: Vec::new(),
            holds,
            line: rail_line(at, canvas, false, CANVAS_DIVIDER_PX),
            flat: false,
            reach: [far, !far],
        }
    }

    /// Whether the line divides two standing panes: the window paints it.
    #[must_use]
    pub const fn divides(&self) -> bool {
        self.reach[0] && self.reach[1]
    }

    /// Whether `other` lies on this very line.
    pub(super) fn shares(&self, other: &Self) -> bool {
        let near = |a: f32, b: f32| (a - b).abs() < 0.5;
        let (one, two) = (self.line, other.line);
        self.flat == other.flat
            && near(one.x, two.x)
            && near(one.y, two.y)
            && near(one.w, two.w)
            && near(one.h, two.h)
    }

    /// The scene's name for the restore of one pane behind it.
    #[must_use]
    pub fn control_id(slot: PaneSlot) -> String {
        format!("pane_menu.{slot}.rail")
    }

    /// The handle on a canvas of `area`: centred on the line, shifted and at
    /// last shortened to stay inside with its outline.
    #[must_use]
    pub fn handle(&self, area: CanvasRect, lit: bool) -> RailHandle {
        let panes = self.holds.panes();
        let (thick, long) = match (panes > 1, lit) {
            (true, _) => HANDLE_COUNT_PX,
            (false, true) => HANDLE_LIT_PX,
            (false, false) => HANDLE_PX,
        };
        let radius = if panes > 1 { 4.0 } else { thick / 2.0 };
        let (w, h) = if self.flat {
            (long, thick)
        } else {
            (thick, long)
        };
        let rim = HANDLE_OUTLINE_PX;
        let place = |from: f32, length: f32, low: f32, room: f32, want: f32| {
            let size = want.min(room - 2.0 * rim).max(0.0);
            let at = from + (length - size) / 2.0;
            let last = (low + room - rim - size).max(low);
            (at.max(low + rim).min(last), size)
        };
        let (x, w) = place(self.line.x, self.line.w, area.x, area.w, w);
        let (y, h) = place(self.line.y, self.line.h, area.y, area.h, h);
        RailHandle {
            rect: CanvasRect::new(x, y, w, h),
            radius,
            count: (panes > 1).then_some(panes),
            lit,
        }
    }

    /// Where a press takes it, to click or to drag, on a canvas of `area`:
    /// [`COLLAPSED_HIT_PX`] across the line, centred between two standing
    /// panes, else all of it on the standing one's side; along it, clear of the
    /// buttons it runs over. A flat line lies under a strip of tabs and over a
    /// header, so there it is the handle's own length. Never less than the
    /// handle.
    #[must_use]
    pub fn press(&self, area: CanvasRect) -> CanvasRect {
        let (hit, at, line) = (COLLAPSED_HIT_PX, self.at(), self.line);
        let handle = self.handle(area, true).rect;
        let start = match self.reach {
            [true, false] => at - hit,
            [false, true] => at,
            _ => at - hit / 2.0,
        };
        if self.flat {
            let top = start.min(handle.y);
            let bottom = (start + hit).max(handle.bottom());
            return CanvasRect::new(handle.x, top, handle.w, bottom - top);
        }
        let (left, right) = (start.min(handle.x), (start + hit).max(handle.right()));
        let top = (line.y + PRESS_CLEAR_PX).max(area.y).min(handle.y);
        let bottom = (line.bottom() - PRESS_CLEAR_PX).max(handle.bottom());
        CanvasRect::new(left, top, right - left, bottom - top)
    }

    /// The part of `area` left to this handle when another one, at `held`,
    /// already stands on its line: below it, clear of it lit.
    #[must_use]
    pub fn below(area: CanvasRect, held: CanvasRect) -> CanvasRect {
        let top = held.y + held.h / 2.0 + HANDLE_LIT_PX.1 / 2.0 + HANDLES_GAP_PX;
        let top = top.clamp(area.y, area.bottom());
        CanvasRect::new(area.x, top, area.w, area.bottom() - top)
    }

    /// Where the line stands across its split.
    #[must_use]
    pub fn at(&self) -> f32 {
        if self.flat {
            self.line.y + self.line.h / 2.0
        } else {
            self.line.x + self.line.w / 2.0
        }
    }
}

/// The line `divider` points thick centred at `at`, across `cross`.
#[must_use]
pub(crate) fn rail_line(at: f32, cross: CanvasRect, flat: bool, divider: f32) -> CanvasRect {
    let start = at - divider / 2.0;
    if flat {
        CanvasRect::new(cross.x, start, cross.w, divider)
    } else {
        CanvasRect::new(start, cross.y, divider, cross.h)
    }
}

/// The runs of folded neighbours among `count` children, each its first and
/// last index.
pub(crate) fn runs(count: usize, folded: impl Fn(usize) -> bool) -> Vec<(usize, usize)> {
    let mut out: Vec<(usize, usize)> = Vec::new();
    for at in (0..count).filter(|at| folded(*at)) {
        match out.last_mut() {
            Some((_, last)) if *last + 1 == at => *last = at,
            _ => out.push((at, at)),
        }
    }
    out
}

impl CanvasState {
    /// The column painter's fold of one side of the flow pane, the flow
    /// pane's own (`flow`) or the charts beside it, on `canvas`: its line lies
    /// on the canvas's edge, so there is only its handle.
    #[must_use]
    pub fn side_rail(&self, flow: bool, canvas: CanvasRect) -> Rail {
        let panes = self.side_panes(flow);
        let holds = RailHolds::of(panes.iter().map(|(_, kind)| *kind));
        Rail {
            slots: panes.into_iter().map(|(slot, _)| slot).collect(),
            ..Rail::at_edge(canvas, flow, holds)
        }
    }

    /// The flow pane (`flow`) or the charts beside it in its split, those
    /// folded when one side is.
    fn side_panes(&self, flow: bool) -> Vec<(PaneSlot, PaneKind)> {
        let Some((children, index)) = self.flow_split() else {
            return Vec::new();
        };
        if flow {
            return children[index].panes();
        }
        let beside = (children.iter().enumerate()).filter(|(at, _)| *at != index);
        let folded = |child: &&super::tree::PaneTree| child.railed(&|slot| self.pin(slot));
        let any = beside.clone().any(|(_, child)| folded(&child));
        let held = beside.filter(|(_, child)| !any || folded(child));
        held.flat_map(|(_, child)| child.panes()).collect()
    }
}
