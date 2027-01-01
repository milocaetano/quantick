//! What stands for folded panes: the handle on the line where they went, what
//! it says, where it takes the pointer and when it lights.
//!
//! One look for every fold on every painter, as the trader picked it (option 2
//! of the mock). A fold costs no width: its line is the divider the open
//! neighbours already share, and nothing at the canvas's edge. The handle is
//! painted over the panes, centred on that line or flush against the edge, and
//! wholly inside the canvas, so it never moves layout.

use super::metrics::{CANVAS_DIVIDER_PX, COLLAPSED_HIT_PX};
use super::presets::PaneKind;
use super::state::CanvasState;
use super::tree::{CanvasRect, PaneSlot, PaneTree, SplitAxis};

/// The handle, thick across its line by long along it: at rest and under the
/// pointer with no pane behind it, and with a count of more than one.
pub const HANDLE_PX: (f32, f32) = (4.0, 36.0);
pub const HANDLE_LIT_PX: (f32, f32) = (6.0, 52.0);
pub const HANDLE_COUNT_PX: (f32, f32) = (14.0, 36.0);
/// How thick a handle is with one pane behind it: room for its faint `1`, and
/// still within 9 px of an edge, off the prices.
const HANDLE_ONE_THICK_PX: f32 = 7.0;
/// The same on a flat handle, whose digit stands across its thickness: 7 px cut
/// the `1` at the canvas's edge, and no prices lie above or below it.
const HANDLE_ONE_FLAT_PX: f32 = 11.0;
/// A counted handle where its line leaves no room for a whole one.
pub const HANDLE_SHORT_PX: (f32, f32) = (14.0, 20.0);
/// The outline around the handle, outside its fill.
pub const HANDLE_OUTLINE_PX: f32 = 1.0;
/// The gap a handle between two panes cuts in their line at its ends.
pub const HANDLE_GAP_PX: f32 = 2.0;
/// The line painted along the canvas's edge, where no divider stands.
const EDGE_LINE_PX: f32 = 1.0;
/// The stretch of line a lit handle needs.
const LIT_ROOM_PX: f32 = HANDLE_LIT_PX.1 + 2.0 * HANDLE_GAP_PX;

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

/// A handle as drawn: its fill, that fill's corner radii (top left, top right,
/// bottom left, bottom right), its outline's width on the left, top, right and
/// bottom, and the count of the panes behind it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RailHandle {
    pub rect: CanvasRect,
    pub corners: [f32; 4],
    pub outline: [f32; 4],
    pub count: Option<usize>,
    pub lit: bool,
}

impl RailHandle {
    /// The tab hanging at the top centre of `canvas`, counting the charts a
    /// maximize hid. Shallow enough to stay on the pane's header.
    #[must_use]
    pub fn top_tab(canvas: CanvasRect, count: usize, lit: bool) -> Self {
        let (high, wide) = HANDLE_COUNT_PX;
        let x = canvas.x + (canvas.w - wide) / 2.0;
        let rim = HANDLE_OUTLINE_PX;
        Self {
            rect: CanvasRect::new(x, canvas.y, wide, high),
            corners: [0.0, 0.0, 4.0, 4.0],
            outline: [rim, 0.0, rim, rim],
            count: Some(count),
            lit,
        }
    }
}

/// What is drawn beside the lines of a canvas, for [`Rail::stand`].
#[derive(Clone, Debug, Default)]
pub struct Beside {
    /// The focused pane's band, outlined inside it.
    pub focus: Option<CanvasRect>,
    /// Pane headers and other handles.
    pub taken: Vec<CanvasRect>,
    /// The order flow's band.
    pub flow: Option<CanvasRect>,
    /// The panes' price axes.
    pub prices: Vec<CanvasRect>,
    /// The strips of the docked panes' closed price axes.
    pub closed: Vec<CanvasRect>,
    /// The panes' layout strips, each with where its tabs end.
    pub strips: Vec<(CanvasRect, f32)>,
}

/// Where a handle stands: its rail there, the area it stays and is pressed in,
/// the line to paint along the canvas's edge, and whether it lies on the order
/// flow's header.
#[derive(Clone, Debug, PartialEq)]
pub struct RailStand {
    pub rail: Rail,
    pub area: CanvasRect,
    pub line: Option<CanvasRect>,
    pub on_flow: bool,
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

    /// The canvas edge it lies on in `area`: 0 the left or top one, 1 the right
    /// or bottom one. A line inside the canvas has none.
    fn edge(&self, area: CanvasRect) -> Option<usize> {
        let area = if self.flat { turned(area) } else { area };
        let near = |edge: f32| (self.at() - edge).abs() <= CANVAS_DIVIDER_PX;
        match self.reach {
            [false, true] if near(area.x) => Some(0),
            [true, false] if near(area.right()) => Some(1),
            _ => None,
        }
    }

    /// Where it stands on `canvas` among what is drawn `beside` it. On an edge
    /// its line is the canvas's outermost pixels, but over a row of layout tabs
    /// at the bottom the tabs' own top. The handle of more than one pane folded
    /// to the right stands off the prices.
    #[must_use]
    pub fn stand(&self, canvas: CanvasRect, beside: &Beside) -> RailStand {
        let (mut rail, mut line) = (self.clone(), None);
        let edge = self.edge(canvas);
        let outlined = |at: CanvasRect, focus: CanvasRect| {
            let (at, focus) = (self.upright(at), self.upright(focus));
            at.x >= focus.x && at.right() <= focus.right()
        };
        let foot = |(strip, _): &&(CanvasRect, f32)| {
            self.flat && edge == Some(1) && (strip.bottom() - canvas.bottom()).abs() <= 1.0
        };
        let tabs: Vec<_> = beside.strips.iter().filter(foot).collect();
        if let Some((strip, _)) = tabs.first() {
            rail.line = rail_line(strip.y, self.line, true, CANVAS_DIVIDER_PX);
            rail.reach = [true, true];
            let on = |(at, end): &&(CanvasRect, f32)| {
                CanvasRect::new(at.x, at.y, (end - at.x).max(0.0), at.h)
            };
            let area = rail.stretch(canvas, &tabs.iter().map(on).collect::<Vec<_>>());
            if area.w >= LIT_ROOM_PX {
                return RailStand {
                    rail,
                    area,
                    line,
                    on_flow: false,
                };
            }
            // Tabs all along: above their row, and never over one.
            rail.reach = self.reach;
            let area = CanvasRect::new(canvas.x, canvas.y, canvas.w, strip.y - canvas.y);
            return RailStand {
                rail,
                area,
                line,
                on_flow: false,
            };
        }
        if let Some(edge) = edge {
            let area = self.upright(canvas);
            let at = [area.x, area.right() - EDGE_LINE_PX][edge];
            let own = self.upright(self.line);
            rail.line = self.upright(CanvasRect::new(at, own.y, EDGE_LINE_PX, own.h));
            let bare = beside.focus.is_none_or(|focus| !outlined(rail.line, focus));
            line = bare.then_some(rail.line);
        }
        let mut taken = Vec::new();
        if !self.flat {
            taken.extend_from_slice(&beside.taken);
            taken.extend(beside.strips.iter().map(|(at, _)| *at));
            if edge == Some(1) && self.holds.panes() > 1 {
                taken.extend_from_slice(&beside.prices);
            }
        }
        let area = rail.stretch(canvas, &taken);
        let area = rail.clear_of(area, &beside.closed);
        let middle = area.x + area.w / 2.0;
        let on_flow = self.flat
            && edge == Some(0)
            && (beside.flow).is_some_and(|flow| (flow.x..flow.right()).contains(&middle));
        RailStand {
            rail,
            area,
            line,
            on_flow,
        }
    }

    /// `area` cut to the handle's own length where its press covers a closed
    /// price axis in `strips`, which has no other place to be pressed.
    fn clear_of(&self, area: CanvasRect, strips: &[CanvasRect]) -> CanvasRect {
        let press = self.press(area);
        let covered = |strip: &CanvasRect| {
            let across = strip.x < press.right() && strip.right() > press.x;
            across && strip.y < press.bottom() && strip.bottom() > press.y
        };
        if self.flat || !strips.iter().any(covered) {
            return area;
        }
        let RailHandle { rect, outline, .. } = self.handle(area, true);
        let long = rect.h + outline[1] + outline[3];
        CanvasRect::new(area.x, rect.y - outline[1], area.w, long)
    }

    /// `at` as an upright line's canvas has it, and back.
    fn upright(&self, at: CanvasRect) -> CanvasRect {
        if self.flat { turned(at) } else { at }
    }

    /// The stretch of its line, on a canvas of `area`, that a handle stands in
    /// and takes its press on, clear of everything `taken` along it. The free
    /// one nearest the line's middle with room for a lit handle, else the
    /// longest.
    fn stretch(&self, area: CanvasRect, taken: &[CanvasRect]) -> CanvasRect {
        let (line, area) = (self.upright(self.line), self.upright(area));
        let across = self.across();
        let mut spans: Vec<_> = (taken.iter().map(|at| self.upright(*at)))
            .filter(|at| at.x < across.1 && at.right() > across.0)
            .map(|at| (at.y, at.bottom()))
            .collect();
        spans.sort_by(|a, b| a.0.total_cmp(&b.0));
        let end = line.bottom().min(area.bottom());
        spans.push((end, end));
        let middle = line.y + line.h / 2.0;
        let room = LIT_ROOM_PX;
        let mut from = line.y.max(area.y);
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
        self.upright(CanvasRect::new(area.x, from, area.w, to - from))
    }

    /// The handle in `area`, its [`RailStand::area`]: centred on the line, or
    /// flush against the canvas's edge with only its inner corners rounded;
    /// shifted and at last shortened to stay inside with its outline.
    #[must_use]
    pub fn handle(&self, area: CanvasRect, lit: bool) -> RailHandle {
        let (panes, edge) = (self.holds.panes(), self.edge(area));
        let (line, area) = (self.upright(self.line), self.upright(area));
        let rim = HANDLE_OUTLINE_PX;
        let gap = if edge.is_some() { rim } else { HANDLE_GAP_PX };
        let (thick, long) = match (panes, lit) {
            (0, true) => HANDLE_LIT_PX,
            (0, false) => HANDLE_PX,
            (1, _) => {
                let thick = [HANDLE_ONE_THICK_PX, HANDLE_ONE_FLAT_PX][usize::from(self.flat)];
                (thick, [HANDLE_PX.1, HANDLE_LIT_PX.1][usize::from(lit)])
            }
            _ if area.h < HANDLE_COUNT_PX.1 + 2.0 * gap => HANDLE_SHORT_PX,
            _ => HANDLE_COUNT_PX,
        };
        let radius = if panes > 0 { 4.0 } else { thick / 2.0 };
        let thin = thick.min(area.w - 2.0 * rim).max(0.0);
        let x = match edge {
            Some(0) => area.x + EDGE_LINE_PX,
            Some(_) => area.right() - EDGE_LINE_PX - thin,
            None => (line.x + (line.w - thin) / 2.0)
                .max(area.x + rim)
                .min(area.right() - rim - thin),
        };
        // Along the line it moves by its lit length, so lighting keeps its centre.
        let fit = |want: f32| want.min(area.h - 2.0 * gap).max(0.0);
        let most = fit(long.max(if panes > 1 { long } else { HANDLE_LIT_PX.1 }));
        let last = (area.bottom() - gap - most).max(area.y);
        let y = (line.y + (line.h - most) / 2.0).max(area.y + gap).min(last);
        let rect = CanvasRect::new(x, y + (most - fit(long)) / 2.0, thin, fit(long));
        let [near, far] = [Some(0), Some(1)].map(|side| if edge == side { 0.0 } else { 1.0 });
        let (left, right) = (near * radius, far * radius);
        let (corners, outline) = if self.flat {
            (
                [left, left, right, right],
                [gap, near * rim, gap, far * rim],
            )
        } else {
            (
                [left, right, left, right],
                [near * rim, gap, far * rim, gap],
            )
        };
        RailHandle {
            rect: self.upright(rect),
            corners,
            outline,
            count: (panes > 0).then_some(panes),
            lit,
        }
    }

    /// Where a press takes it, to click or to drag, in `area`, its
    /// [`RailStand::area`]: [`COLLAPSED_HIT_PX`] across the line and all along
    /// the area, or a flat handle's own length. Never less than the handle.
    #[must_use]
    pub fn press(&self, area: CanvasRect) -> CanvasRect {
        let handle = self.handle(area, true).rect;
        let (from, hit) = (self.upright(area), COLLAPSED_HIT_PX);
        let (start, end) = match self.edge(area) {
            Some(0) => (from.x, from.x + hit),
            Some(_) => (from.right() - hit, from.right()),
            None => self.across(),
        };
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

/// `at` with its axes swapped.
const fn turned(at: CanvasRect) -> CanvasRect {
    CanvasRect::new(at.y, at.x, at.h, at.w)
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

    /// `names` of the panes in `slots`, those alike told apart by where each
    /// stands: "upper" to "lower" in a column, "left" to "right" in a row, by
    /// number where neither says it.
    #[must_use]
    pub fn told_apart(&self, slots: &[PaneSlot], names: Vec<String>) -> Vec<String> {
        let mut node = self.tree();
        let mut words = None;
        while let PaneTree::Split { axis, children, .. } = node {
            let holds = |child: &&PaneTree| slots.iter().all(|slot| child.holds(*slot));
            if let Some(child) = children.iter().find(holds) {
                node = child;
                continue;
            }
            let one = |child: &PaneTree| slots.iter().filter(|slot| child.holds(**slot)).count();
            words = (children.iter().all(|child| one(child) <= 1)).then_some(match axis {
                SplitAxis::Row => ["left", "middle", "right"],
                SplitAxis::Column => ["upper", "middle", "lower"],
            });
            break;
        }
        let place = |at: usize| {
            let alike = |upto: usize| names[..upto].iter().filter(|n| **n == names[at]).count();
            let (nth, all) = (alike(at), alike(names.len()));
            match (all, words) {
                (1, _) => names[at].clone(),
                (2, Some(words)) => format!("{} · {}", names[at], words[nth * 2]),
                (3, Some(words)) => format!("{} · {}", names[at], words[nth]),
                _ => format!("{} · {}", names[at], nth + 1),
            }
        };
        (0..names.len()).map(place).collect()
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
        let folded = |child: &&PaneTree| child.railed(&|slot| self.pin(slot));
        let any = beside.clone().any(|(_, child)| folded(&child));
        let held = beside.filter(|(_, child)| !any || folded(child));
        held.flat_map(|(_, child)| child.panes()).collect()
    }
}
