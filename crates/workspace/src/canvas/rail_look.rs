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

    /// The stretch of its line, on a canvas of `area`, that a handle stands in
    /// and takes its press on, clear of everything `taken` beside it: headers,
    /// layout strips, another handle. The free one nearest the line's middle
    /// with room for a lit handle, else the longest. A flat line lies between a
    /// strip and a header all along, and keeps `area`.
    #[must_use]
    pub fn stretch(&self, area: CanvasRect, taken: &[CanvasRect]) -> CanvasRect {
        if self.flat {
            return area;
        }
        let across = self.across();
        let mut spans: Vec<_> = (taken.iter())
            .filter(|at| at.x < across.1 && at.right() > across.0)
            .map(|at| (at.y, at.bottom()))
            .collect();
        spans.sort_by(|a, b| a.0.total_cmp(&b.0));
        let end = self.line.bottom().min(area.bottom());
        spans.push((end, end));
        let middle = self.line.y + self.line.h / 2.0;
        let room = HANDLE_LIT_PX.1 + 2.0 * HANDLE_OUTLINE_PX;
        let mut from = self.line.y.max(area.y);
        let mut best: Option<((f32, f32), (f32, f32))> = None;
        for (top, bottom) in spans {
            let to = top.min(end);
            if to > from {
                let short = (room - (to - from)).max(0.0);
                let low = from + room / 2.0;
                let off = (middle - middle.min(to - room / 2.0).max(low)).abs();
                let key = (short, if short > 0.0 { 0.0 } else { off });
                if best.is_none_or(|(held, _)| key < held) {
                    best = Some((key, (from, to)));
                }
            }
            from = from.max(bottom);
        }
        let (from, to) = best.map_or((area.y, area.bottom()), |(_, at)| at);
        CanvasRect::new(area.x, from, area.w, to - from)
    }

    /// The handle in `area`, its [`Self::stretch`]: centred on the line,
    /// shifted and at last shortened to stay inside with its outline.
    #[must_use]
    pub fn handle(&self, area: CanvasRect, lit: bool) -> RailHandle {
        let panes = self.holds.panes();
        let (thick, long) = match (panes > 1, lit) {
            (true, _) => HANDLE_COUNT_PX,
            (false, true) => HANDLE_LIT_PX,
            (false, false) => HANDLE_PX,
        };
        let radius = if panes > 1 { 4.0 } else { thick / 2.0 };
        let rim = HANDLE_OUTLINE_PX;
        // Along the line it moves by its lit length, so lighting keeps its centre.
        let place = |(from, length): (f32, f32), (low, room): (f32, f32), want: f32, most: f32| {
            let fit = |want: f32| want.min(room - 2.0 * rim).max(0.0);
            let last = (low + room - rim - fit(most)).max(low);
            let at = (from + (length - fit(most)) / 2.0).max(low + rim).min(last);
            (at + (fit(most) - fit(want)) / 2.0, fit(want))
        };
        let (line, most) = (self.line, long.max(HANDLE_LIT_PX.1));
        let wide = ((line.x, line.w), (area.x, area.w));
        let tall = ((line.y, line.h), (area.y, area.h));
        let rect = if self.flat {
            let (x, w) = place(wide.0, wide.1, long, most);
            let (y, h) = place(tall.0, tall.1, thick, thick);
            CanvasRect::new(x, y, w, h)
        } else {
            let (x, w) = place(wide.0, wide.1, thick, thick);
            let (y, h) = place(tall.0, tall.1, long, most);
            CanvasRect::new(x, y, w, h)
        };
        RailHandle {
            rect,
            radius,
            count: (panes > 1).then_some(panes),
            lit,
        }
    }

    /// Where a press takes it, to click or to drag, in `area`, its
    /// [`Self::stretch`]: [`COLLAPSED_HIT_PX`] across the line and all along
    /// the stretch, or a flat handle's own length. Never less than the handle.
    #[must_use]
    pub fn press(&self, area: CanvasRect) -> CanvasRect {
        let handle = self.handle(area, true).rect;
        let (start, end) = self.across();
        if self.flat {
            let (top, bottom) = (start.min(handle.y), end.max(handle.bottom()));
            return CanvasRect::new(handle.x, top, handle.w, bottom - top);
        }
        let (left, right) = (start.min(handle.x), end.max(handle.right()));
        CanvasRect::new(left, area.y, right - left, area.h)
    }

    /// Its press across the line: centred between two standing panes, else all
    /// of it on the standing one's side.
    fn across(&self) -> (f32, f32) {
        let (hit, at) = (COLLAPSED_HIT_PX, self.at());
        let start = match self.reach {
            [true, false] => at - hit,
            [false, true] => at,
            _ => at - hit / 2.0,
        };
        (start, start + hit)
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
