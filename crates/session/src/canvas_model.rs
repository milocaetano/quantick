//! One tab's canvas arrangement, owned whole and headless: which panes the
//! canvas shows, the width and heights the trader gave them, the folds, the
//! divider drag in flight, what the context panes not built yet will open
//! with, and from those the panes on screen and the one holding focus.
//!
//! The window keeps only what a frame paints — the drawn rectangles, the
//! floats, the menus — around one [`CanvasModel`]. Pane counts come in as
//! `built`, the context charts the tab has standing.

use quantick_chart::state::BarConfiguration;
use quantick_chart_interaction::pane::PaneSide;
use quantick_chart_interaction::pane_focus::{DrawnPanes, resolve_focus};
use quantick_workspace::canvas::{
    CanvasRect, CanvasState, ColumnHold, PaneMode, Rail, SeamDrag, Seats, revealed, seat_drawn,
    seat_mode,
};
use quantick_workspace::canvas_layout::{
    self, CanvasLayout, ContextStack, DEFAULT_PANE_FRACTION, MAX_CONTEXT_PANES, PaneKind,
};
use quantick_workspace::context_opening::ContextOpening;

/// The geometry owner of one tab's canvas, less what a frame paints.
#[derive(Debug)]
pub struct CanvasModel {
    /// Which panes this tab's canvas shows. In-session only for now: per-tab
    /// chrome persistence is the open question §14 leaves to `ui-state.toml`,
    /// and this field with `split_fraction` and the tab's focus is what it
    /// would write.
    pub layout: CanvasLayout,
    /// The canvas as the headless model holds it: the pane tree, the folds,
    /// the maximized pane and the floating ones. Picked layouts and the
    /// `canvas.*` capabilities change it; a layout the column painter cannot
    /// draw, or any fold or maximize, is painted from it.
    pub state: CanvasState,
    /// The context column's share of the canvas width while it is shown.
    ///
    /// Kept while the column is collapsed, which is what it springs back to.
    /// One number and one flag rather than two numbers: a separate "restore"
    /// field would be a second opinion about the same width.
    pub split_fraction: f32,
    /// Retained context heights and the geometry of their last drawn stack.
    pub context_stack: ContextStack,
    /// The divider or rail drag in flight.
    pub drag: Option<ColumnHold>,
    /// The tree seam drag in flight, its travel counted from the press.
    pub seam_drag: Option<SeamDrag>,
    /// Which built time pane each time slot of [`Self::state`] shows, kept
    /// across edits so a removed chart never moves another; a picked layout
    /// seats them afresh.
    pub seats: Seats,
    /// Set when the split is asked for and the time pane does not exist yet;
    /// drained by the tab's pending layout on the following frame.
    pub pending_context_panes: usize,
    /// The interval the time pane opens on when it is first built. The
    /// header's default unless the feed declared one (`default_bars` with a
    /// time-showing `default_layout`); once the pane exists, its own header
    /// owns the interval and this is never read again.
    pub time_pane_opening_interval_ms: i64,
    /// The bar rule each context pane opens on, by slot, when a restored
    /// workspace recorded them. A slot past the end of this list opens on
    /// `time_pane_opening_interval_ms`, which is what every tab did while the
    /// stack held one chart.
    pub context_opening_bars: Vec<BarConfiguration>,
    /// The layout each context pane opens on, by slot, from a restored
    /// workspace. A slot past the end takes what a fresh pane takes: the
    /// focused pane's layout.
    pub context_opening: ContextOpening,
    /// Whether the time pane opens with its indicator legend folded, for the
    /// same reason the interval above is stashed: a restored workspace names
    /// the fold a frame before the pane it belongs to exists.
    pub time_pane_opening_legend_collapsed: bool,
}

impl Default for CanvasModel {
    fn default() -> Self {
        Self {
            layout: CanvasLayout::Single,
            state: CanvasState::from_preset(CanvasLayout::Single.preset()),
            split_fraction: DEFAULT_PANE_FRACTION,
            context_stack: ContextStack::default(),
            drag: None,
            seam_drag: None,
            seats: Seats::default(),
            pending_context_panes: 0,
            time_pane_opening_interval_ms: quantick_engine::DEFAULT_TIME_INTERVAL_MS,
            context_opening_bars: Vec::new(),
            context_opening: ContextOpening::default(),
            time_pane_opening_legend_collapsed: false,
        }
    }
}

impl CanvasModel {
    /// The canvas half of a layout switch. A layout chosen from the picker
    /// shows the panes its thumbnail drew, so the folds open even when the
    /// layout is the one already selected. Returns the focus the switch
    /// reveals, or `None` when the layout did not change, as past the cap.
    pub fn switch_layout(
        &mut self,
        layout: CanvasLayout,
        built_context_panes: usize,
        focus: PaneSide,
    ) -> Option<PaneSide> {
        let previous = self.layout;
        let preset = layout.preset();
        if !self.state.apply_preset(preset) && self.state.preset() != Some(preset) {
            return None;
        }
        // `apply_preset` opened every fold. Leaving the column collapsed
        // meant the cell lit, two panes were promised, and its handle
        // arrived instead. Before the early return, because picking the
        // arrangement that is *already* selected is exactly how a trader asks
        // for the charts they can see promised in a lit cell — and a return
        // above this line answered that with the handle.
        self.context_stack.expand();
        self.seats.clear();
        if layout == previous {
            return None;
        }
        self.layout = layout;
        // Set, never raised: switching to a three-pane layout and back before
        // the next frame used to leave the count where the wider layout put
        // it, and the tab then built a pane no layout had asked for — seeded
        // from the whole retained tape and fed every trade thereafter.
        let wanted = preset.count(PaneKind::Time);
        self.pending_context_panes = wanted.saturating_sub(built_context_panes);
        Some(match revealed(previous.preset(), preset) {
            Some(PaneKind::Time) => PaneSide::Time(0),
            Some(_) => PaneSide::Flow,
            None => focus,
        })
    }

    /// The bar rules the context charts not built yet open on, top first.
    /// None leaves what they would open on: the timeframe is the tab's.
    pub fn open_context_on(&mut self, context_bars: &[BarConfiguration]) {
        // The top chart's interval is also the one every slot past the list
        // opens on, which is what a one-chart file has always meant.
        let Some(top) = context_bars.first() else {
            return;
        };
        self.time_pane_opening_interval_ms =
            (top.time_interval_ms()).unwrap_or(quantick_engine::DEFAULT_TIME_INTERVAL_MS);
        let bars = context_bars.iter().copied();
        self.context_opening_bars = bars.take(MAX_CONTEXT_PANES).collect();
    }

    /// Put the context column, or the flow pane (`flow`), away to its rail or
    /// bring it back: one fold in the canvas model, whichever painter draws.
    /// Folding one side opens the other. Answers whether anything changed.
    pub fn fold(&mut self, flow: bool, collapsed: bool) -> bool {
        self.state.fold_flow_side(flow, collapsed)
    }

    /// Whether the context column and the flow pane are folded.
    #[must_use]
    pub fn folds(&self) -> (bool, bool) {
        self.state.flow_side_folds()
    }

    /// What the context charts' toggle asks for: `true` puts them away,
    /// `false` brings them back, and `None` with no docked flow pane beside
    /// them to give the room to.
    #[must_use]
    pub fn context_toggle(&self) -> Option<bool> {
        let beside_flow = self.state.has_flow_sides();
        beside_flow.then(|| !self.folds().0 && self.column_painted())
    }

    /// Whether the column painter draws this frame; anything else is painted
    /// from [`Self::state`]'s tree.
    #[must_use]
    pub fn column_painted(&self) -> bool {
        (self.state).column_painted(self.layout.preset(), self.layout.is_column())
    }

    /// One split on a column layout, owned by the painter drawing: see
    /// `CanvasState::mirror_split`.
    pub fn mirror_split(&mut self, columns: bool) {
        let (preset, split) = (self.layout.preset(), &mut self.split_fraction);
        let _ = self.layout.is_column() && self.state.mirror_split(preset, split, columns);
    }

    /// Put the column painter's split where the layout's tree puts the flow
    /// pane, so a picked layout draws exactly what its thumbnail drew.
    pub fn split_to_preset(&mut self) {
        if self.layout.is_column() && self.layout.shows_time() {
            self.split_fraction = (self.layout.preset().flow_left()).unwrap_or(self.split_fraction);
        }
    }

    /// Whether the column holds context charts to draw: held, `built`, and
    /// not collapsed.
    #[must_use]
    pub fn shows_context_charts(&self, built: usize) -> bool {
        self.layout.shows_time() && built > 0 && !self.folds().0
    }

    /// Folded by the canvas model; while the columns draw, read off its rails.
    #[must_use]
    pub fn pane_collapsed(&self, side: PaneSide) -> bool {
        if !self.column_painted() {
            let (seat, seats) = (side.index().checked_sub(1), self.seats.current(&self.state));
            return seat_mode(&self.state, &seats, seat) == Some(PaneMode::Minimized);
        }
        let railed = |seat| {
            let mut held = self.seats.held().iter();
            held.any(|(slot, at)| *at == seat && self.state.railed().contains(slot))
        };
        match side {
            PaneSide::Flow => self.folds().1 && self.layout.shows_time(),
            PaneSide::Time(seat) => (self.folds().0 && self.layout.shows_flow()) || railed(seat),
        }
    }

    /// Whether the flow pane stands in an OS window of its own, where the
    /// canvas draws no band for it.
    #[must_use]
    pub fn flow_in_own_window(&self) -> bool {
        seat_mode(&self.state, &self.seats, None) == Some(PaneMode::OsWindow)
    }

    /// `op` on the stack as the canvas model folds it: `canvas_layout::on_stack`.
    pub fn on_stack<R>(&mut self, op: impl FnOnce(&mut ContextStack) -> R) -> R {
        let model = (&mut self.state, &mut self.seats, self.layout.is_column());
        canvas_layout::on_stack(&mut self.context_stack, model, op)
    }

    /// The stack's folds as drawn in `column`: `canvas_layout::stack_rails`.
    #[must_use]
    pub fn stack_rails(&self, column: CanvasRect) -> Vec<(Rail, usize)> {
        let model = (&self.state, &self.seats);
        canvas_layout::stack_rails(&self.context_stack, model, column)
    }

    #[must_use]
    pub fn context_height_shares(&self) -> Vec<f32> {
        self.context_stack.height_shares()
    }

    #[must_use]
    pub fn context_collapsed_slots(&self) -> Vec<bool> {
        let model = (&self.state, &self.seats, self.layout.is_column());
        canvas_layout::stack_collapsed(&self.context_stack, model)
    }

    pub fn restore_context_heights(&mut self, shares: &[f32], collapsed: &[bool]) {
        self.on_stack(|stack| stack.restore(shares, collapsed));
    }

    /// How many context panes the layout draws — bounded by the `built`
    /// ones, for the frame between asking for a layout and its panes being
    /// built.
    #[must_use]
    pub fn context_panes_shown(&self, built: usize) -> usize {
        self.layout.preset().count(PaneKind::Time).min(built)
    }

    /// The panes on screen: the canvas model's, unless the column painter
    /// draws, whose collapse flags hold.
    #[must_use]
    pub fn drawn_panes(&self, built: usize) -> DrawnPanes {
        if !self.column_painted() {
            let seats = self.seats.current(&self.state);
            let model = |seat| seat_drawn(&self.state, &seats, seat);
            let time = (0..built).map(|seat| model(Some(seat)));
            return DrawnPanes::new(model(None), time);
        }
        let open = |side| !self.pane_collapsed(side);
        let time = (0..self.context_panes_shown(built)).map(|slot| open(PaneSide::Time(slot)));
        DrawnPanes::new(self.layout.shows_flow() && open(PaneSide::Flow), time)
    }

    /// The pane the chrome speaks for, given the `focus` the trader asked
    /// for. Only a split canvas has a choice to make: a single-pane layout
    /// *is* its one visible pane, whatever the last split left `focus` set
    /// to. Time falls back to the flow pane for the frame between asking for
    /// the layout and the pane being built.
    #[must_use]
    pub fn focused_side(&self, built: usize, focus: PaneSide) -> PaneSide {
        // Read from what is *drawn*, never from which variant or collapse flag
        // it is. Deciding by flag is how a click on the second context chart
        // did nothing once the flow pane was put away: focus fell to the top
        // chart and the click was thrown away. A pane nobody can see never
        // holds focus either, or order entry, the ladder and the trade HUD go
        // dead on the one pane that is drawn.
        // Nothing drawn yet is the frame between asking for a layout and its
        // pane being built; a layout with no flow pane names its context chart.
        let fallback = if built > 0 && !self.layout.shows_flow() {
            PaneSide::Time(0)
        } else {
            PaneSide::Flow
        };
        resolve_focus(focus, self.drawn_panes(built)).unwrap_or(fallback)
    }
}

#[cfg(test)]
#[path = "canvas_model_tests.rs"]
mod tests;
