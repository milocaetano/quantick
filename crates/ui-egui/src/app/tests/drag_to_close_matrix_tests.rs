//! The drag-to-close matrix: every registered layout, every divider it
//! draws, folding each side of it, at two window sizes, in the main window
//! and in a market window torn off it, all through the pointer's own events
//! (a press on the divider, a move in steps, a release), never a call.
//!
//! Each case checks what the trader sees and what an agent reads: the folded
//! side leaves its handle and no width (no pane band, no line at the canvas
//! edge), its neighbour takes all of the pair's room, a click on the handle of
//! one chart opens it where it was and on one of several lists them, and the
//! handle dragged back opens every pane under the hand. The scene and the canvas
//! readback name the fold where it is painted. Cases come from the preset
//! table and each preset's tree, so a registered layout is covered by being
//! registered. Every failure is gathered into one table before the test
//! fails, so a run says everything that is wrong at once.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
#![allow(clippy::unreachable)]
use crate::panel_test_support::TestPass as _;

use super::*;

use crate::canvas_layout::{CANVAS_DIVIDER_PX, LAYOUT_PRESETS};
use crate::floating_panes::{model_rect, screen_rect};
use quantick_appearance::Token;
use quantick_workspace::arrangement::{
    TabId,
    windows::{TransferTarget, WindowId},
};
use quantick_workspace::canvas::{
    CanvasRect, LayoutPreset, PaneSlot, PaneTree, Rail, RailStand, SeamAddress, SplitAxis,
    slot_seat, tree_rails, tree_seams,
};
use std::{cell::RefCell, rc::Rc};

/// The two windows the main-window cases run in: a trading monitor and a
/// laptop. A torn-off case runs at the laptop size only (`SIZES[1]`).
const SIZES: [egui::Vec2; 2] = [egui::vec2(1600.0, 1000.0), egui::vec2(1100.0, 650.0)];
/// The layouts a torn-off market window runs the matrix for: a torn-off
/// window differs from the main one only in where its frames run and in the
/// main window's tab it must leave alone, so one layout per painter, each
/// with a divider on both axes, covers it.
const TORN_OFF: [&str; 2] = ["charts-4", "stack2+flow"];
/// How many moves a drag takes between its press and its release.
const STEPS: usize = 12;
/// How far two edges may differ and still be one edge.
const SLACK: f32 = 0.5;
/// How far along its cross span a hand grabs a divider or a rail: off the
/// middle, where the dividers of a 2 x 2 grid cross.
const GRAB_AT: f32 = 0.3;
/// How far a middle rail is dragged open the way it did not fold: past the
/// fold threshold, short of the neighbour's floor.
const OTHER_WAY_PX: f32 = 130.0;
/// How far a drag that comes back goes first: under every floor and fold.
const OUT_AND_BACK_PX: f32 = 40.0;
/// Float rounding in a share, far under a point on any screen.
const ROUNDING: f32 = 1e-4;
/// A hand's jitter at the press, under any seam's pick.
const JITTER_PX: f32 = 1.0;
/// Most frames a layout gets to build its charts before a case starts.
const SETTLE_FRAMES: usize = 60;

/// The fills a frame painted, with their rectangles.
type Fills = Vec<(egui::Rect, egui::Color32)>;

fn fills(output: &egui::FullOutput) -> Fills {
    (painted_rects(output).into_iter())
        .map(|shape| (shape.rect, shape.fill))
        .collect()
}

/// A market window torn off the main one, painted as eframe paints it: its
/// own viewport, run inside the main window's frame, with its own pointer.
struct Child {
    /// The tab left in the main window, which no drag in this one may move.
    root_tab: u64,
    events: Rc<RefCell<Vec<egui::Event>>>,
    painted: Rc<RefCell<Fills>>,
}

/// Where a case's frames run, and the channel ends that keep its feeds open.
struct Rig {
    ctx: egui::Context,
    size: egui::Vec2,
    child: Option<Child>,
    /// The case's tab: the active one, or the torn-off window's.
    tab: u64,
    _feeds: (
        mpsc::Sender<FeedEvent>,
        mpsc::Receiver<FeedCommand>,
        mpsc::Sender<DepthEvent>,
        Option<TabEnds>,
    ),
}

impl Rig {
    /// One frame with `events` on the case's window: the fills painted there.
    fn frame(&self, app: &mut QuantickApp, events: Vec<egui::Event>) -> Fills {
        let none = egui::Modifiers::NONE;
        let Some(child) = &self.child else {
            return fills(&run_frame_sized(app, &self.ctx, self.size, events, none));
        };
        *child.events.borrow_mut() = events;
        run_frame_sized(app, &self.ctx, TEST_WINDOW, Vec::new(), none);
        child.painted.borrow().clone()
    }

    /// A press at `from`, [`STEPS`] moves to `to` and a release there, then
    /// a frame to settle: the fills that frame painted.
    fn drag(&self, app: &mut QuantickApp, from: egui::Pos2, to: egui::Pos2) -> Fills {
        self.frame(app, vec![egui::Event::PointerMoved(from)]);
        let press = vec![egui::Event::PointerMoved(from), pointer_button(from, true)];
        self.frame(app, press);
        for step in 1..=STEPS {
            let at = from.lerp(to, step as f32 / STEPS as f32);
            self.frame(app, vec![egui::Event::PointerMoved(at)]);
        }
        let release = vec![egui::Event::PointerMoved(to), pointer_button(to, false)];
        self.frame(app, release);
        self.frame(app, Vec::new())
    }

    /// A press at the first of `points`, [`STEPS`] moves to each next one,
    /// a release at the last, then a frame to settle.
    fn drag_through(&self, app: &mut QuantickApp, points: &[egui::Pos2]) {
        let from = points[0];
        self.frame(app, vec![egui::Event::PointerMoved(from)]);
        self.frame(
            app,
            vec![egui::Event::PointerMoved(from), pointer_button(from, true)],
        );
        for leg in points.windows(2) {
            for step in 1..=STEPS {
                let at = leg[0].lerp(leg[1], step as f32 / STEPS as f32);
                self.frame(app, vec![egui::Event::PointerMoved(at)]);
            }
        }
        let to = points[points.len() - 1];
        self.frame(
            app,
            vec![egui::Event::PointerMoved(to), pointer_button(to, false)],
        );
        self.frame(app, Vec::new());
    }

    /// A press and a release at `at` without a move between.
    fn click(&self, app: &mut QuantickApp, at: egui::Pos2) {
        self.frame(app, vec![egui::Event::PointerMoved(at)]);
        self.frame(
            app,
            vec![egui::Event::PointerMoved(at), pointer_button(at, true)],
        );
        self.frame(
            app,
            vec![egui::Event::PointerMoved(at), pointer_button(at, false)],
        );
        self.frame(app, Vec::new());
    }

    fn tab<'a>(&self, app: &'a QuantickApp) -> &'a crate::shell::Tab {
        tab_by_id(app, self.tab)
    }
}

fn tab_by_id(app: &QuantickApp, id: u64) -> &crate::shell::Tab {
    let mut tabs = app.runtime.tabs.iter_with_ids();
    tabs.find(|(held, _)| *held == id)
        .expect("the case's tab")
        .1
}

/// A fresh app at `size` laid out as `preset`, settled; `torn` tears the
/// case's tab off into a market window of its own, the main window keeping
/// a second tab laid out the same.
fn laid_out(preset: &'static LayoutPreset, size: egui::Vec2, torn: bool) -> (QuantickApp, Rig) {
    let ctx = egui::Context::default();
    pin_frame_clock(&ctx);
    let (mut app, events, commands, book) = test_app();
    run_frame_sized(&mut app, &ctx, size, Vec::new(), egui::Modifiers::NONE);
    _ = quantick_session::tab::layout::pick(app.active_tab_mut(), preset);
    let root_tab = app.runtime.tabs.active_id();
    let mut rig = Rig {
        ctx,
        size,
        child: None,
        tab: root_tab,
        _feeds: (events, commands, book, None),
    };
    if torn {
        rig._feeds.3 = Some(open_second_tab(&mut app, &rig.ctx, "ETHUSDT"));
        _ = quantick_session::tab::layout::pick(app.active_tab_mut(), preset);
        rig.tab = app.runtime.tabs.active_id();
        assert_ne!(rig.tab, root_tab, "the second market is its own tab");
        let (transfer, target) = (TabId(rig.tab), TransferTarget::NewWindow);
        let moved = app.runtime.tabs.transfer_tab(transfer, target, 0);
        let window = moved.expect("the tab tears off").destination;
        rig.child = Some(tear_off(&rig.ctx, window, size, root_tab));
    }
    // Every chart the layout names is built a frame at a time: settle until
    // each draws its band.
    for _ in 0..SETTLE_FRAMES {
        rig.frame(&mut app, Vec::new());
        if rig.tab(&app).ui.drawn_bands.len() == preset.kinds.len() {
            break;
        }
    }
    rig.frame(&mut app, Vec::new());
    (app, rig)
}

/// Paint market window `window` as a native child `size` big, focused, its
/// pointer events whatever the rig queues for the frame.
fn tear_off(ctx: &egui::Context, window: WindowId, size: egui::Vec2, root_tab: u64) -> Child {
    let events: Rc<RefCell<Vec<egui::Event>>> = Rc::default();
    let painted: Rc<RefCell<Fills>> = Rc::default();
    let (queued, seen) = (Rc::clone(&events), Rc::clone(&painted));
    let id = super::super::native_windows::viewport(window);
    ctx.set_embed_viewports(false);
    egui::Context::set_immediate_viewport_renderer(move |ctx, mut viewport| {
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, size);
        let mut input = egui::RawInput {
            viewport_id: viewport.ids.this,
            screen_rect: Some(screen),
            events: if viewport.ids.this == id {
                std::mem::take(&mut *queued.borrow_mut())
            } else {
                Vec::new()
            },
            ..Default::default()
        };
        let info = input.viewports.entry(viewport.ids.this).or_default();
        info.native_pixels_per_point = Some(1.0);
        info.inner_rect = Some(screen);
        info.focused = Some(viewport.ids.this == id);
        let output = ctx.test_pass(input, |ctx| ctx.root_ui(|ui| (viewport.viewport_ui_cb)(ui)));
        if viewport.ids.this == id {
            *seen.borrow_mut() = fills(&output);
        }
    });
    Child {
        root_tab,
        events,
        painted,
    }
}

/// One case: fold the side of `seam` before it (`first`) or after it.
struct Case {
    preset: &'static LayoutPreset,
    size: egui::Vec2,
    seam: SeamAddress,
    axis: SplitAxis,
    first: bool,
    torn: bool,
}

impl Case {
    fn row(&self) -> String {
        let line = ["horizontal", "vertical"][usize::from(self.axis == SplitAxis::Row)];
        let way = match (self.axis, self.first) {
            (SplitAxis::Row, true) => "left",
            (SplitAxis::Row, false) => "right",
            (SplitAxis::Column, true) => "up",
            (SplitAxis::Column, false) => "down",
        };
        let window = if self.torn { "torn-off" } else { "main" };
        format!(
            "{} | {:?}/{} {line} | {way} | {window} {}x{}",
            self.preset.id, self.seam.path, self.seam.index, self.size.x, self.size.y
        )
    }
}

/// Every seam `tree` lays out, with the axis of its split: each split's
/// own, then its children's.
fn seams_of(tree: &PaneTree) -> Vec<(SeamAddress, SplitAxis)> {
    fn walk(node: &PaneTree, path: &mut Vec<usize>, out: &mut Vec<(SeamAddress, SplitAxis)>) {
        let PaneTree::Split { axis, children, .. } = node else {
            return;
        };
        for index in 0..children.len().saturating_sub(1) {
            let path = path.clone();
            out.push((SeamAddress { path, index }, *axis));
        }
        for (at, child) in children.iter().enumerate() {
            path.push(at);
            walk(child, path, out);
            path.pop();
        }
    }
    let mut out = Vec::new();
    walk(tree, &mut Vec::new(), &mut out);
    out
}

/// The panes on each side of `seam` in `tree`, in reading order.
fn pair_of(tree: &PaneTree, seam: &SeamAddress) -> [Vec<PaneSlot>; 2] {
    let mut node = tree;
    for at in &seam.path {
        let PaneTree::Split { children, .. } = node else {
            unreachable!("a seam's path runs through splits");
        };
        node = &children[*at];
    }
    let PaneTree::Split { children, .. } = node else {
        unreachable!("a seam divides a split");
    };
    let slots = |child: &PaneTree| child.panes().into_iter().map(|(slot, _)| slot).collect();
    [
        slots(&children[seam.index]),
        slots(&children[seam.index + 1]),
    ]
}

/// Every case of the matrix: the presets in `ids` (all with `None`), each
/// size, each divider, each side.
fn cases(ids: Option<&[&str]>, torn: bool) -> Vec<Case> {
    let presets = LAYOUT_PRESETS.iter();
    let presets = presets.filter(|preset| ids.is_none_or(|ids| ids.contains(&preset.id)));
    let mut out = Vec::new();
    for preset in presets {
        for size in SIZES {
            for (seam, axis) in seams_of(preset.tree) {
                for first in [true, false] {
                    let seam = seam.clone();
                    out.push(Case {
                        preset,
                        size,
                        seam,
                        axis,
                        first,
                        torn,
                    });
                }
            }
        }
    }
    out
}

fn along(rect: egui::Rect, axis: SplitAxis) -> (f32, f32) {
    match axis {
        SplitAxis::Row => (rect.left(), rect.right()),
        SplitAxis::Column => (rect.top(), rect.bottom()),
    }
}

fn across(rect: egui::Rect, axis: SplitAxis) -> (f32, f32) {
    match axis {
        SplitAxis::Row => (rect.top(), rect.bottom()),
        SplitAxis::Column => (rect.left(), rect.right()),
    }
}

fn point(axis: SplitAxis, on: f32, off: f32) -> egui::Pos2 {
    match axis {
        SplitAxis::Row => egui::pos2(on, off),
        SplitAxis::Column => egui::pos2(off, on),
    }
}

fn union(rects: &[egui::Rect]) -> Option<egui::Rect> {
    rects.iter().copied().reduce(egui::Rect::union)
}

fn same(a: egui::Rect, b: egui::Rect) -> bool {
    (a.min - b.min).length() < SLACK && (a.max - b.max).length() < SLACK
}

/// The window's side for each of `slots`.
fn sides(tab: &crate::shell::Tab, slots: &[PaneSlot]) -> Vec<PaneSide> {
    let mut seats = tab.canvas.seats.clone();
    let seat = |slot: &PaneSlot| slot_seat(&tab.canvas.state, &mut seats, *slot);
    let seats: Vec<_> = slots.iter().filter_map(seat).collect();
    (seats.into_iter())
        .map(|seat| seat.map_or(PaneSide::Flow, PaneSide::Time))
        .collect()
}

/// The bands the window drew this frame for `sides`.
fn bands(tab: &crate::shell::Tab, sides: &[PaneSide]) -> Vec<egui::Rect> {
    let drawn = tab.ui.drawn_bands.iter();
    let ours = drawn.filter(|(side, _)| sides.contains(side));
    ours.map(|(_, band)| *band).collect()
}

/// Every band the window drew, in a fixed order.
fn all_bands(tab: &crate::shell::Tab) -> Vec<(usize, egui::Rect)> {
    let drawn = tab.ui.drawn_bands.iter();
    let mut out: Vec<_> = drawn.map(|(side, band)| (side.index(), *band)).collect();
    out.sort_by_key(|(index, _)| *index);
    out
}

/// Whether the window shows `slot` (`side`) folded: on a rail of the model,
/// or folded by the column painter's own stack.
fn folded(tab: &crate::shell::Tab, slot: PaneSlot, side: PaneSide) -> bool {
    let canvas = &tab.canvas;
    canvas.state.railed().contains(&slot)
        || (canvas.column_painted() && canvas.pane_collapsed(side))
}

/// What a click must leave alone: the canvas model, the column split and
/// the stack's heights and folds.
type Held = (
    quantick_workspace::canvas::CanvasState,
    f32,
    Vec<f32>,
    Vec<bool>,
);

/// Every share of `tree`, depth first.
fn tree_shares(tree: &PaneTree, out: &mut Vec<f32>) {
    if let PaneTree::Split {
        children, shares, ..
    } = tree
    {
        out.extend(shares.iter());
        for child in children.iter() {
            tree_shares(child, out);
        }
    }
}

/// Whether `tab` holds what `before` held but for float rounding in the
/// tree's shares and the split, far under a point on any screen: what a
/// drag replayed back to its press may leave. The stack's heights and every
/// fold must match exactly.
fn rounded(before: &Held, tab: &crate::shell::Tab) -> bool {
    let after = held(tab);
    let shares = |held: &Held| {
        let mut out = Vec::new();
        tree_shares(held.0.tree(), &mut out);
        out
    };
    let (was, now) = (shares(before), shares(&after));
    let close = |a: f32, b: f32| (a - b).abs() < ROUNDING;
    before.0.railed() == after.0.railed()
        && before.0.tree().panes() == after.0.tree().panes()
        && was.len() == now.len()
        && was.iter().zip(&now).all(|(a, b)| close(*a, *b))
        && close(before.1, after.1)
        && (&before.2, &before.3) == (&after.2, &after.3)
}

/// How `after` differs from `before`, if it does.
fn moved_by(before: &Held, after: &Held) -> Option<String> {
    if before == after {
        return None;
    }
    let read = |held: &Held| {
        let model = (
            held.0.tree().clone(),
            held.0.railed().iter().copied().collect::<Vec<_>>(),
        );
        format!(
            "model {model:?}, split {}, stack {:?} {:?}",
            held.1, held.2, held.3
        )
    };
    Some(format!("{} -> {}", read(before), read(after)))
}

fn held(tab: &crate::shell::Tab) -> Held {
    let canvas = &tab.canvas;
    (
        canvas.state.clone(),
        canvas.split_fraction,
        canvas.context_height_shares(),
        canvas.context_collapsed_slots(),
    )
}

/// Where the hand finds `seam` on screen, as the painter drawing it lays it.
fn divider(tab: &crate::shell::Tab, seam: &SeamAddress) -> Option<egui::Rect> {
    if tab.canvas.column_painted() {
        return match seam.path.as_slice() {
            [] => tab.ui.canvas_divider,
            [0] => tab.ui.context_dividers.get(seam.index).copied(),
            _ => None,
        };
    }
    let whole = tab.canvas.last_canvas;
    let seams = tree_seams(&tab.canvas.state, whole, CANVAS_DIVIDER_PX).into_iter();
    let mut ours = seams.filter(|held| held.address == *seam);
    ours.next().map(|held| screen_rect(held.rect))
}

/// Where the handle of the fold of `slot` at `seam` stands, and its line as the
/// painter drawing it lays it.
fn rail_of(
    (tab, ctx): (&crate::shell::Tab, &egui::Context),
    seam: &SeamAddress,
    folded: (PaneSlot, PaneSide),
) -> Option<(RailStand, Rail)> {
    let (rail, canvas) = laid_rail(tab, seam, folded)?;
    let stand = crate::shell::canvas::rail_stand(tab, ctx, &rail, screen_rect(canvas));
    Some((stand, rail))
}

fn laid_rail(
    tab: &crate::shell::Tab,
    seam: &SeamAddress,
    (slot, side): (PaneSlot, PaneSide),
) -> Option<(Rail, CanvasRect)> {
    let (canvas, whole) = (&tab.canvas, tab.canvas.last_canvas);
    if !canvas.column_painted() {
        let rails = tree_rails(&canvas.state, whole, CANVAS_DIVIDER_PX);
        let mut rails = rails.into_iter().map(|fold| fold.rail);
        return Some((rails.find(|rail| rail.slots.contains(&slot))?, whole));
    }
    if seam.path.is_empty() {
        return Some((canvas.state.side_rail(side == PaneSide::Flow, whole), whole));
    }
    let (column, _) = crate::shell::canvas::context_stack_geometry(canvas, &tab.time_panes)?;
    let rails = canvas.stack_rails(model_rect(column)).into_iter();
    let mut rails = rails.map(|(rail, _)| rail);
    let rail = rails.find(|rail| rail.slots.contains(&slot))?;
    Some((rail, model_rect(column)))
}

fn scene_rect(bounds: &quantick_control_wire::scene::SceneBoundsSnapshot) -> Option<egui::Rect> {
    let value = |decimal: &quantick_control::wire::CanonicalDecimal| decimal.as_str().parse().ok();
    let (x, y) = (value(&bounds.x_pt)?, value(&bounds.y_pt)?);
    let (w, h) = (value(&bounds.width_pt)?, value(&bounds.height_pt)?);
    Some(egui::Rect::from_min_size(
        egui::pos2(x, y),
        egui::vec2(w, h),
    ))
}

/// What a case reads before its fold: the pair, where the hand grabs, and
/// every band as the window drew it.
struct Before {
    pair: [Vec<PaneSlot>; 2],
    /// The side that folds and the side that stays, as slots and as sides.
    fold: (Vec<PaneSlot>, Vec<PaneSide>),
    open: (Vec<PaneSlot>, Vec<PaneSide>),
    /// The divider's centre along the axis, and the pair's band.
    divider: f32,
    pair_band: egui::Rect,
    /// Where the hand grabs the divider across it.
    off: f32,
    bands: Vec<(usize, egui::Rect)>,
}

fn read_before(case: &Case, tab: &crate::shell::Tab) -> Result<Before, String> {
    let pair = pair_of(tab.canvas.state.tree(), &case.seam);
    let [first, second] = pair.clone();
    let (fold, open) = if case.first {
        (first, second)
    } else {
        (second, first)
    };
    let (fold_sides, open_sides) = (sides(tab, &fold), sides(tab, &open));
    let column = tab.canvas.column_painted();
    let grab = divider(tab, &case.seam)
        .ok_or_else(|| format!("no divider drawn (column painter: {column})"))?;
    let pair_band = union(&bands(
        tab,
        &[fold_sides.clone(), open_sides.clone()].concat(),
    ))
    .ok_or("the pair draws no band")?;
    let (cross_lo, cross_hi) = across(grab, case.axis);
    let on = along(grab, case.axis);
    Ok(Before {
        pair,
        fold: (fold, fold_sides),
        open: (open, open_sides),
        divider: (on.0 + on.1) / 2.0,
        pair_band,
        off: cross_lo + (cross_hi - cross_lo) * GRAB_AT,
        bands: all_bands(tab),
    })
}

/// The fold just made: the folded side is its handle, the neighbour
/// takes its room, and the model, the scene and the canvas read
/// say so where it is painted. Answers the fold and its area, `None`
/// when there is none to go on with.
fn check_fold(
    (case, rig, app): (&Case, &Rig, &QuantickApp),
    before: &Before,
    painted: &Fills,
    found: &mut Vec<String>,
) -> Option<(RailStand, Rail)> {
    let (axis, tab) = (case.axis, rig.tab(app));
    let ((fold, fold_sides), (open, open_sides)) = (&before.fold, &before.open);
    let unfolded = |(slot, side): (&PaneSlot, &PaneSide)| !folded(tab, *slot, *side);
    let left: Vec<_> = fold
        .iter()
        .zip(fold_sides)
        .filter(|at| unfolded(*at))
        .collect();
    if !left.is_empty() {
        let drawn = union(&bands(tab, fold_sides));
        found.push(format!("did not fold: {left:?} still drawn at {drawn:?}"));
        return None;
    }
    let opened: Vec<_> = open
        .iter()
        .zip(open_sides)
        .filter(|at| !unfolded(*at))
        .collect();
    if !opened.is_empty() {
        found.push(format!("the open side folded too: {opened:?}"));
    }
    let column = tab.canvas.column_painted();
    let Some((stand, laid)) = rail_of((tab, &rig.ctx), &case.seam, (fold[0], fold_sides[0])) else {
        found.push(format!("folded, but no handle (column painter: {column})"));
        return None;
    };
    let (lo, hi) = along(before.pair_band, axis);
    let leftover = bands(tab, fold_sides);
    if !leftover.is_empty() {
        found.push(format!("a folded pane still draws its band: {leftover:?}"));
    }
    match union(&bands(tab, open_sides)).map(|band| along(band, axis)) {
        None => found.push("the neighbour draws no band".to_owned()),
        Some((near, far)) => {
            let (at_near, at_far) = (near - lo, hi - far);
            if at_near.abs() > SLACK || at_far.abs() > SLACK {
                found.push(format!(
                    "the neighbour stops {at_near} and {at_far} px short of the pair's edges"
                ));
            }
        }
    }
    // The hand that folded it still rests on it, so it is lit when in reach.
    let handles = [false, true].map(|lit| screen_rect(stand.rail.handle(stand.area, lit).rect));
    check_paint((rig, (&stand, &laid), handles), painted, found);
    check_reads((app, tab), (fold, fold_sides), handles, found);
    Some((stand, laid))
}

/// The handle is painted, and its line: the divider, or the canvas's edge.
fn check_paint(
    (rig, (stand, laid), handles): (&Rig, (&RailStand, &Rail), [egui::Rect; 2]),
    painted: &Fills,
    found: &mut Vec<String>,
) {
    let palette = crate::theme::get(&rig.ctx);
    let rests = [Token::FoldHandle, Token::FoldCount, Token::FlowKeyUnlitInk];
    let inks = [&rests[..], &[Token::FoldHandleHover]];
    let shown = |lit: usize| {
        let mut fills = painted.iter();
        fills.any(|(at, fill)| {
            inks[lit].iter().any(|ink| *fill == *palette.get(*ink)) && same(*at, handles[lit])
        })
    };
    if !shown(0) && !shown(1) {
        found.push(format!("no handle painted at {handles:?}"));
    }
    let wanted = laid.divides().then_some(laid.line).or(stand.line);
    let line = screen_rect(wanted.unwrap_or(laid.line));
    let lined = (painted.iter()).any(|(at, fill)| *fill == palette.border() && same(*at, line));
    if lined != wanted.is_some() {
        found.push(format!("a divider line at {line:?}: {lined}"));
    }
}

/// Two surfaces: the scene bounds the handle painted for the folded `slots`,
/// and the canvas read names them.
fn check_reads(
    (app, tab): (&QuantickApp, &crate::shell::Tab),
    (slots, sides): (&[PaneSlot], &[PaneSide]),
    handles: [egui::Rect; 2],
    found: &mut Vec<String>,
) {
    let scene = crate::control::scene_snapshot(app);
    let rails: Vec<_> = (scene.controls.iter())
        .filter(|control| control.control_id.ends_with(".rail"))
        .filter_map(|control| control.bounds.as_ref().and_then(scene_rect))
        .collect();
    if !rails
        .iter()
        .any(|at| handles.iter().any(|ours| same(*at, *ours)))
    {
        found.push(format!(
            "the scene lists no handle at {handles:?}: {rails:?}"
        ));
    }
    for side in sides {
        let id = format!("pane.{}.canvas", tab.pane(*side).id);
        let shown = (scene.controls.iter()).find(|control| control.control_id == id);
        if let Some(bounds) = shown.and_then(|control| control.bounds.as_ref()) {
            let at = scene_rect(bounds);
            found.push(format!("the scene still bounds folded {id} at {at:?}"));
        }
    }
    let drawn = tab.canvas.drawn();
    let view = quantick_control_handlers::canvas::view(&tab.canvas.state, drawn);
    let mut read: Vec<PaneSlot> = (view.panes.iter())
        .filter(|pane| pane.railed)
        .map(|pane| pane.slot)
        .collect();
    let mut shown = slots.to_vec();
    read.sort_unstable();
    shown.sort_unstable();
    if read != shown {
        found.push(format!(
            "the canvas read rails {read:?}, the window folds {shown:?}"
        ));
    }
}

/// The fold just made again, between two open charts: its handle dragged either
/// way opens it.
fn check_other_way(
    (case, rig, app): (&Case, &Rig, &mut QuantickApp),
    before: &Before,
    found: &mut Vec<String>,
) {
    for way in [-1.0, 1.0] {
        let tab = rig.tab(app);
        let folded_at = (before.fold.0[0], before.fold.1[0]);
        let Some((stand, laid)) = rail_of((tab, &rig.ctx), &case.seam, folded_at) else {
            found.push("folded again, no handle".to_owned());
            return;
        };
        if tab.canvas.column_painted() || !laid.divides() {
            return;
        }
        let mid = screen_rect(stand.rail.handle(stand.area, false).rect).center();
        let by = |way: f32| mid + point(case.axis, way, 0.0).to_vec2();
        // A hand's 1 px jitter the other way first must not pick the seam.
        rig.drag_through(app, &[mid, by(-way * JITTER_PX), by(way * OTHER_WAY_PX)]);
        let tab = rig.tab(app);
        let pair = before.pair.concat();
        let shut =
            (pair.iter().zip(sides(tab, &pair))).any(|(slot, side)| folded(tab, *slot, side));
        if shut {
            found.push(format!(
                "dragged {way:+} from the middle handle, still folded"
            ));
            return;
        }
        // Folded again for the next way, from where the divider now stands.
        let Ok(again) = read_before(case, rig.tab(app)) else {
            found.push("opened, but its divider is not drawn".to_owned());
            return;
        };
        let (pair_lo, pair_hi) = along(again.pair_band, case.axis);
        let edge = if case.first {
            pair_lo + 1.0
        } else {
            pair_hi - 1.0
        };
        let press = point(case.axis, again.divider, again.off);
        rig.drag(app, press, point(case.axis, edge, again.off));
    }
}

/// Every chart of the case open where `before` had it, or what is not.
fn check_open(case: &Case, tab: &crate::shell::Tab, before: &Before) -> Option<String> {
    let after = all_bands(tab);
    let near = |a: egui::Rect, b: egui::Rect| {
        (a.min - b.min).length() <= 1.0 && (a.max - b.max).length() <= 1.0
    };
    let moved: Vec<_> = (before.bands.iter().zip(&after))
        .filter(|((a, at), (b, bt))| a != b || !near(*at, *bt))
        .collect();
    (before.bands.len() != after.len() || !moved.is_empty())
        .then(|| format!("{}: {} charts, {moved:?}", case.preset.id, after.len()))
}

/// One case run start to end; what went wrong, in the order it was found.
fn run_case(case: &Case) -> Vec<String> {
    let (mut app, rig) = laid_out(case.preset, case.size, case.torn);
    let app = &mut app;
    let root_before = (rig.child.as_ref()).map(|child| held(tab_by_id(app, child.root_tab)));
    let before = match read_before(case, rig.tab(app)) {
        Ok(before) => before,
        Err(why) => return vec![why],
    };
    let mut found = Vec::new();
    let axis = case.axis;
    let press = point(axis, before.divider, before.off);
    let still = held(rig.tab(app));
    rig.click(app, press);
    if let Some(how) = moved_by(&still, &held(rig.tab(app))) {
        found.push(format!(
            "a click on the open divider changed the canvas: {how}"
        ));
    }
    // A drag that comes back to where it was pressed moves nothing.
    let still = held(rig.tab(app));
    let out = point(axis, before.divider + OUT_AND_BACK_PX, before.off);
    rig.drag_through(app, &[press, out, press]);
    if let Some(how) =
        moved_by(&still, &held(rig.tab(app))).filter(|_| !rounded(&still, rig.tab(app)))
    {
        found.push(format!("a drag out and back changed the canvas: {how}"));
    }
    // The fold, dragged to just inside the pair's far edge.
    let (lo, hi) = along(before.pair_band, axis);
    let edge = if case.first { lo + 1.0 } else { hi - 1.0 };
    let painted = rig.drag(app, press, point(axis, edge, before.off));
    let Some((stand, _)) = check_fold((case, &rig, app), &before, &painted, &mut found) else {
        return found;
    };
    // A click opens the one chart behind the handle, or lists several.
    let middle = screen_rect(stand.rail.handle(stand.area, false).rect).center();
    let still = held(rig.tab(app));
    rig.click(app, middle);
    if stand.rail.slots.len() == 1 {
        if let Some(how) = check_open(case, rig.tab(app), &before) {
            found.push(format!("a click opened it elsewhere: {how}"));
        }
        rig.drag(app, press, point(axis, edge, before.off));
    } else {
        if let Some(how) = moved_by(&still, &held(rig.tab(app))) {
            found.push(format!("a click for the list changed the canvas: {how}"));
        }
        rig.frame(app, vec![key_press(egui::Key::Escape)]);
    }
    // Dragged back to where the divider stood it opens there.
    let off = across(egui::Rect::from_pos(middle), axis).0;
    rig.drag(app, middle, point(axis, before.divider, off));
    if let Some(how) = check_open(case, rig.tab(app), &before) {
        found.push(format!("dragged back, open elsewhere: {how}"));
        return found;
    }
    // Folded again, a handle between two charts opens either way.
    rig.drag(app, press, point(axis, edge, before.off));
    check_other_way((case, &rig, app), &before, &mut found);
    if let (Some(child), Some(root)) = (&rig.child, root_before)
        && held(tab_by_id(app, child.root_tab)) != root
    {
        found.push("the main window's tab moved".to_owned());
    }
    found
}

/// Findings that wait on a decision, listed rather than fixed: a layout, a
/// divider and the start of what remained. Each must still be found, so the
/// list cannot outlive its finding. None waits: a stacked chart's fold is the
/// canvas model's (#1057), so its rail is in the scene and the canvas read.
const AWAITING_DECISION: [(&str, &str, &str); 0] = [];

/// Which entry of [`AWAITING_DECISION`] `case`'s finding `what` is, if any.
fn awaiting(case: &Case, what: &str) -> Option<usize> {
    let divider = format!("{:?}/{}", case.seam.path, case.seam.index);
    (AWAITING_DECISION.iter()).position(|(layout, at, start)| {
        case.preset.id == *layout && divider == *at && what.starts_with(start)
    })
}

/// Run `cases`, each on a fresh app; panic with the table of every failure
/// not awaiting a decision, or when a listed one is no longer found.
fn run_matrix(cases: &[Case]) {
    let mut table = Vec::new();
    let mut seen = [false; AWAITING_DECISION.len()];
    for case in cases {
        for what in run_case(case) {
            match awaiting(case, &what) {
                Some(at) => seen[at] = true,
                None => table.push(format!("{} | {what}", case.row())),
            }
        }
    }
    for ((layout, at, start), seen) in AWAITING_DECISION.iter().zip(seen) {
        let ran = cases.iter().any(|case| case.preset.id == *layout);
        assert!(
            seen || !ran,
            "{layout} {at} \"{start}\" is no longer found: drop it from the list"
        );
    }
    assert!(
        table.is_empty(),
        "{} of {} cases left something behind:\nlayout | divider | direction | window | what remained\n{}",
        table.len(),
        cases.len(),
        table.join("\n")
    );
}

/// Every layout, every divider, each side, both window sizes, in the main
/// window, through pointer events.
#[test]
fn every_divider_of_every_layout_closes_by_dragging_in_the_main_window() {
    let cases = cases(None, false);
    let layouts = LAYOUT_PRESETS
        .iter()
        .filter(|preset| !seams_of(preset.tree).is_empty());
    assert_eq!(
        cases.len(),
        layouts
            .map(|preset| seams_of(preset.tree).len() * 2 * SIZES.len())
            .sum::<usize>(),
        "every divider of every layout, both sides, both sizes"
    );
    run_matrix(&cases);
}

/// The matrix in a market window torn off the main one, which keeps a tab
/// laid out the same that no drag there may move: [`TORN_OFF`] at the
/// laptop size, the main window's pass covering every layout and size.
#[test]
fn every_divider_closes_by_dragging_in_a_torn_off_market_window() {
    let mut cases = cases(Some(&TORN_OFF), true);
    cases.retain(|case| case.size == SIZES[1]);
    run_matrix(&cases);
}

/// A stacked chart folded by its divider, then the context column folded
/// whole by the column divider, then the column's rail dragged across to
/// fold the flow pane: the chart folded inside the column stays folded.
#[test]
fn a_stacked_fold_outlives_the_column_dragged_edge_to_edge() {
    let preset = crate::canvas_layout::preset("stack2+flow").expect("a preset");
    let (mut app, rig) = laid_out(preset, SIZES[0], false);
    let app = &mut app;
    let stack = SeamAddress {
        path: vec![0],
        index: 0,
    };
    let lower = pair_of(rig.tab(app).canvas.state.tree(), &stack)[1][0];
    let across = |rect: egui::Rect| rect.top() + rect.height() * GRAB_AT;
    let at = divider(rig.tab(app), &stack).expect("the stack's divider");
    let canvas = crate::floating_panes::screen_rect(rig.tab(app).canvas.last_canvas);
    let x = at.center().x;
    rig.drag(app, at.center(), egui::pos2(x, canvas.bottom() - 1.0));
    assert!(
        rig.tab(app).canvas.state.railed().contains(&lower),
        "folded"
    );
    let column = rig.tab(app).ui.canvas_divider.expect("the column divider");
    let y = across(column);
    let left = egui::pos2(canvas.left() + 1.0, y);
    rig.drag(app, egui::pos2(column.center().x, y), left);
    assert_eq!(rig.tab(app).canvas.folds(), (true, false), "the column");
    let area = rig.tab(app).canvas.last_canvas;
    let rail = rig.tab(app).canvas.state.side_rail(false, area);
    let stand = crate::shell::canvas::rail_stand(rig.tab(app), &rig.ctx, &rail, canvas);
    let rail = screen_rect(stand.rail.handle(stand.area, false).rect);
    let y = rail.center().y;
    let right = egui::pos2(canvas.right() - 1.0, y);
    rig.drag(app, egui::pos2(rail.center().x, y), right);
    let tab = rig.tab(app);
    assert_eq!(tab.canvas.folds(), (false, true), "the flow pane");
    assert!(tab.canvas.state.railed().contains(&lower), "still folded");
    assert!(tab.canvas.pane_collapsed(PaneSide::Time(1)), "drawn folded");
}
