//! A tab's panes as one stack: the flow pane at address `0`, the context
//! charts after it in the order they draw. Addressing, the drawing aim, the
//! shared marks one pane edits on another's store, the footprint grid the
//! context charts follow and the strategy sweep over the stack are decided
//! here once, for any pane that wraps a [`PaneCore`].
//!
//! Contract: the host keeps its flow pane and its context column as two
//! fields and lends them as a [`PaneStack`] or a [`PaneStackMut`]; its pane
//! type implements [`StackPane`] to reach the headless core. The host keeps
//! what the stack cannot see: focus, the canvas model's stack, logging and
//! the account the strategy cleanup lands on.

use crate::error::SessionError;
use quantick_backpressure::worker::WorkerThreads;
use quantick_chart::geometry::PixelRect;
use quantick_chart::state::{BarConfiguration, BarKind};
use quantick_chart::style::ChartStyle;
use quantick_chart_interaction::pane::PaneSide;
use quantick_drawings::gesture::{PaneIndex, SharedEdit, SharedInteraction};
use quantick_drawings::{DrawingBand, DrawingId};
use quantick_engine::DealSample;
use quantick_engine::bar_registry::BarDefinition;
use quantick_engine::bar_selection::{
    BarInputAvailability, SelectionCommand, SelectionEffect, SelectionError,
};
use quantick_layers::ChartLayer;
use quantick_sources::config::FeedCapabilities;
use quantick_strategy::presets::StoredPreset;
use quantick_strategy::sound::Cue;
use quantick_trading::Command;
use quantick_workspace::canvas::MAX_CANVAS_PANES;
use rust_decimal::Decimal;
use smallvec::SmallVec;
use std::collections::BTreeMap;

use crate::pane_core::{PaneCore, PaneFlow};
use crate::strategies::{PaneStrategies, TabStrategies};
use crate::view::PaneView;

/// A pane the stack can hold: one that reaches its headless core.
pub trait StackPane {
    type Threads: WorkerThreads;
    type Flow: PaneFlow;
    fn core(&self) -> &PaneCore<Self::Threads, Self::Flow>;
    fn core_mut(&mut self) -> &mut PaneCore<Self::Threads, Self::Flow>;
}

/// Where the last frame drew a pane's chart.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DrawnChart {
    /// The chart, without its axes and the live lane.
    pub area: PixelRect,
    /// Where the candles ended: the lane's divider, or a closed tape's rail.
    pub candles_right: Option<f32>,
}

/// A pane a tab holds: its core, plus what the tab builds, resets and reads
/// on the window's side of it, where the framing the draw measured and the
/// owners of the layer switches live.
pub trait TabPane: StackPane + Sized {
    /// The flow pane: quantick's own view of `symbol`, opening on bar `spec`,
    /// with the tape and every layer read off it.
    fn flow(id: u64, spec: impl Into<BarConfiguration>, symbol: String) -> Self;
    /// The time pane: the context view beside the flow pane. Time bars of
    /// `interval_ms`, no tape and no flow layers.
    fn time(id: u64, interval_ms: i64) -> Self;
    /// The core's reset, and the framing the draw measured with it;
    /// `keep_readings` keeps deal-counter readings for a rebuild of the same
    /// market.
    fn reset_series_with(&mut self, keep_readings: bool);
    /// [`Self::reset_series_with`], dropping the readings.
    fn reset_series(&mut self) {
        self.reset_series_with(false);
    }
    /// The `[start, end)` slots the last frame showed; `None` before it laid the pane out.
    fn visible_slots(&self) -> Option<(usize, usize)>;
    /// Where the last frame drew the pane; `None` while it is off screen.
    fn drawn_area(&self) -> Option<PixelRect>;
    /// Where the last frame drew the chart inside the pane; `None` before it laid the chart out.
    fn drawn_chart(&self) -> Option<DrawnChart>;
    /// The `(low, high)` price range the last auto fit chose; `None` before
    /// a fit. Apart from [`Self::drawn_chart`], whose chart area it does not wait for.
    fn auto_range(&self) -> Option<(f64, f64)>;
    /// Drop the lane divider the last frame placed, for a series rebuilt from nothing.
    fn forget_lane_divider(&mut self);
    /// Refit the price axis when the pane entered another axis mode (tape or
    /// candles, tape only or not), forgetting the fit the last frame chose.
    fn sync_price_axis_mode(&mut self);
    /// Put the candles' time axis, or with `tape` the tape's, back where it
    /// opened; `false`, and nothing moves, while the last frame laid out no such axis.
    fn reset_time_axis(&mut self, tape: bool) -> bool;
    /// Why the last frame's carve takes no anchor on `band`, when it collapsed
    /// that band; `None` otherwise, the shared rule then deciding.
    fn carved_band_refusal(&self, band: &DrawingBand) -> Option<&'static str>;
    /// Restore the layer switches in `states` as the trader's own.
    fn apply_layer_states(&mut self, states: &BTreeMap<ChartLayer, bool>);
    /// Open with the inheritable switches `from` shows under `style`, as
    /// opening state rather than user edits.
    fn inherit_layer_states(&mut self, from: &Self, style: &ChartStyle);
}

impl<T: WorkerThreads, F: PaneFlow> StackPane for PaneCore<T, F> {
    type Threads = T;
    type Flow = F;
    fn core(&self) -> &Self {
        self
    }
    fn core_mut(&mut self) -> &mut Self {
        self
    }
}

/// The stack, read.
pub struct PaneStack<'a, P> {
    pub flow: &'a P,
    pub context: &'a [P],
}

impl<P> Clone for PaneStack<'_, P> {
    fn clone(&self) -> Self {
        *self
    }
}
impl<P> Copy for PaneStack<'_, P> {}

/// The stack, to act on.
pub struct PaneStackMut<'a, P> {
    pub flow: &'a mut P,
    pub context: &'a mut Vec<P>,
}

impl<'a, P: StackPane> PaneStack<'a, P> {
    /// How many panes the stack holds, drawn or not.
    #[must_use]
    pub fn pane_count(self) -> PaneIndex {
        1 + self.context.len()
    }

    /// The pane at `index`: `0` is the flow pane, `1..` the context stack.
    #[must_use]
    pub fn pane_at(self, index: PaneIndex) -> Option<&'a P> {
        match index {
            0 => Some(self.flow),
            other => self.context.get(other - 1),
        }
    }

    /// The pane on `side`, falling back to the flow pane when that context
    /// slot has never been opened.
    #[must_use]
    pub fn pane(self, side: PaneSide) -> &'a P {
        match side {
            PaneSide::Time(slot) => self.context.get(slot).unwrap_or(self.flow),
            PaneSide::Flow => self.flow,
        }
    }

    /// Every side the stack can address, flow first — the order
    /// [`Self::panes`] walks. The one place "which panes exist" is spelled
    /// out, so a surface that asks each pane a question walks the stack
    /// rather than the two sides the split used to have.
    pub fn sides(self) -> impl Iterator<Item = PaneSide> {
        (0..self.pane_count()).map(PaneSide::from_index)
    }

    /// Every pane holding this market's bars, on screen or not, each beside
    /// the side it answers to — flow first, so a walk of one tab is stable and
    /// a capture stays diffable against the one before it.
    ///
    /// An iterator and not a `Vec`: this is walked per frame by the control
    /// plane's journal comparison, which must not touch the allocator on a
    /// quiet frame.
    pub fn panes(self) -> impl Iterator<Item = (&'a P, PaneSide)> {
        std::iter::once((self.flow, PaneSide::Flow)).chain(
            (self.context.iter().enumerate()).map(|(slot, pane)| (pane, PaneSide::Time(slot))),
        )
    }

    /// The side holding pane `id`, if any does.
    #[must_use]
    pub fn side_of(self, id: u64) -> Option<PaneSide> {
        self.panes()
            .find(|(pane, _)| pane.core().id == id)
            .map(|(_, side)| side)
    }

    /// The pane holding the drawing selection, `focused` first:
    /// `quantick_drawings::gesture::selection_side`.
    #[must_use]
    pub fn drawing_side(self, focused: PaneSide) -> PaneSide {
        let holds = |side| self.pane(side).core().drawings.selected().is_some();
        quantick_drawings::gesture::selection_side(focused, self.sides(), holds)
    }

    /// Sweep the armed instances whose drawing no pane holds any more and
    /// take the cleanup every pane queued, in stack order.
    ///
    /// A drawing a control call removed is swept here, on the frame of the
    /// call: the pane that lost it cannot reach the strategies. Free while
    /// nothing is armed, and allocation-free while nothing is queued.
    pub fn strategy_cleanup(self, strategies: &mut TabStrategies<DrawingId>) -> Vec<Command> {
        if strategies.any_armed() {
            strategies.sweep_orphans(|id, drawing| {
                self.panes().any(|(pane, _)| {
                    let core = pane.core();
                    core.id == id && core.drawings.index_of(drawing).is_some()
                })
            });
        }
        let mut cleanup = Vec::new();
        for (pane, _) in self.panes() {
            cleanup.append(&mut strategies.take_cleanup(&[pane.core().id]));
        }
        cleanup
    }

    /// Sweep the instances on `side` whose drawing is gone — delete-all,
    /// undo, redo — queueing what they owe for the same-frame cleanup.
    pub fn sweep_strategy_orphans(self, side: PaneSide, strategies: &mut TabStrategies<DrawingId>) {
        let core = self.pane(side).core();
        if let Some(pane) = strategies.existing_mut(core.id) {
            pane.sweep_orphans(|id| core.drawings.index_of(id).is_some());
        }
    }

    /// The `trades` rule the pane at `index` switches to: the one its
    /// selector retained, or the registry default where no pane is.
    #[must_use]
    pub fn trades_spec(self, index: PaneIndex) -> BarConfiguration {
        self.pane_at(index).map_or_else(
            || <&BarDefinition>::from(BarKind::Trades).default_config(),
            |pane| *pane.core().spec.retained(BarKind::Trades),
        )
    }

    /// Every pane as the session reads it, flow first: the order an
    /// `InstallPrefix` addresses. `first_visible` is the host's, which knows
    /// what the last frame drew.
    pub fn views(
        self,
        first_visible: impl Fn(&P) -> Option<usize>,
    ) -> SmallVec<[PaneView<'a>; MAX_CANVAS_PANES]> {
        self.panes()
            .map(|(pane, _)| {
                let core = pane.core();
                let state = &core.series.state;
                PaneView {
                    interval_ms: state.spec().time_interval_ms(),
                    first_print_open_ms: state.first_print_open_ms(),
                    first_bar: state.bars().first(),
                    partial: state.partial(),
                    rebuild_pending: core.history_pending(),
                    rebuild_failed: core.history_failed(),
                    first_visible_slot: first_visible(pane),
                }
            })
            .collect()
    }
}

impl<'a, P: StackPane> PaneStackMut<'a, P> {
    /// The stack, read.
    #[must_use]
    pub fn read(&self) -> PaneStack<'_, P> {
        PaneStack {
            flow: self.flow,
            context: self.context,
        }
    }

    /// Move the context pane at `from` to `to`, keeping the rest in order.
    ///
    /// **The one reposition path.** The View menu, the keyboard and the
    /// control plane all arrive here, so none of them can grow its own idea of
    /// what moving a pane does; a drag gesture, when it lands, is sugar over
    /// this call rather than a second implementation of it.
    ///
    /// Addresses are [`PaneIndex`]es, so `0` names the flow pane. The flow
    /// pane does not move: it is the protagonist and its column is the one
    /// thing every preset agrees on. Refused rather than clamped — a caller
    /// that asked to move the heatmap meant something this cannot do, and
    /// quietly moving a different pane would be worse than saying no.
    ///
    /// The context slots moved between, or `None` when nothing moved.
    pub fn move_context_pane(self, from: PaneIndex, to: PaneIndex) -> Option<(usize, usize)> {
        let (from_slot, to_slot) = (from.checked_sub(1)?, to.checked_sub(1)?);
        let len = self.context.len();
        if from_slot >= len || to_slot >= len || from_slot == to_slot {
            return None;
        }
        let pane = self.context.remove(from_slot);
        self.context.insert(to_slot, pane);
        Some((from_slot, to_slot))
    }

    /// The pane at `index`, mutably — see [`PaneStack::pane_at`].
    pub fn pane_at_mut(self, index: PaneIndex) -> Option<&'a mut P> {
        match index {
            0 => Some(self.flow),
            other => self.context.get_mut(other - 1),
        }
    }

    /// The pane on `side`, mutably — see [`PaneStack::pane`].
    pub fn pane_mut(self, side: PaneSide) -> &'a mut P {
        match side {
            PaneSide::Time(slot) => self.context.get_mut(slot).unwrap_or(self.flow),
            PaneSide::Flow => self.flow,
        }
    }

    /// Every pane holding this market's bars, on screen or not, beside its
    /// side. One tape, and however many charts the layout has ever shown
    /// read off it.
    pub fn panes_with_sides_mut(self) -> impl Iterator<Item = (&'a mut P, PaneSide)> {
        std::iter::once((self.flow, PaneSide::Flow)).chain(
            (self.context.iter_mut().enumerate()).map(|(slot, pane)| (pane, PaneSide::Time(slot))),
        )
    }

    /// See [`Self::panes_with_sides_mut`], without the addresses.
    pub fn panes_mut(self) -> impl Iterator<Item = &'a mut P> {
        std::iter::once(self.flow).chain(self.context.iter_mut())
    }

    /// Point exactly one pane at the object whose content is being typed
    /// off-canvas, and clear every other.
    ///
    /// Every pane is written every time on purpose: the flag suppresses an
    /// object's own painting, so a pane left holding a stale index keeps a
    /// note invisible for the rest of the session.
    pub fn set_content_editing(self, target: Option<(PaneSide, usize)>) {
        for (pane, side) in self.panes_with_sides_mut() {
            pane.core_mut().gestures.content_editing =
                target.filter(|(at, _)| *at == side).map(|(_, index)| index);
        }
    }

    /// Aim the drawing chrome at the pane with id `pane`: drop every other
    /// pane's selection, so [`PaneStack::drawing_side`] answers it once the
    /// host focuses the side this returns. The chart menu's object entries
    /// act through the drawing chrome on the chart they were opened on, and
    /// the Ctrl+Z after them must land there too. `None` if no pane has it.
    pub fn aim_drawing_at(self, pane: u64) -> Option<PaneSide> {
        let side = self.read().side_of(pane)?;
        for (other, at) in self.panes_with_sides_mut() {
            if at != side {
                other.core_mut().drawings.select(None);
            }
        }
        Some(side)
    }

    /// Land what each actor pane did to another pane's shared marks on the
    /// store that holds them.
    ///
    /// The gesture brackets travel with the edits so a whole drag started on
    /// a mirror lands as one undo entry on the owning store — the same
    /// coalescing the object gets on its own chart. A selection taken on a
    /// mirror is dropped on the pane that took it, so the tab never holds
    /// two. An interaction naming no owner, or a pane that has since gone,
    /// lands nowhere: landing it on a neighbour chosen by arithmetic would
    /// move an object onto a chart the trader was not working on.
    pub fn apply_shared_interactions(&mut self, edits: &[(PaneIndex, SharedInteraction)]) {
        for &(actor, interaction) in edits {
            let Some(owner) = interaction
                .owner
                .filter(|at| self.read().pane_at(*at).is_some())
            else {
                continue;
            };
            if interaction.begin_gesture
                && let Some(core) = self.owner_core(owner)
            {
                core.drawings.begin_gesture();
            }
            if let Some(edit) = interaction.edit {
                if matches!(edit, SharedEdit::Select(_))
                    && let Some(pane) = self.reborrow().pane_at_mut(actor)
                {
                    pane.core_mut().drawings.select(None);
                }
                if let Some(core) = self.owner_core(owner) {
                    core.shared_marks_mut().apply_edit(edit);
                }
            }
            if interaction.commit_gesture
                && let Some(core) = self.owner_core(owner)
            {
                core.drawings.commit_gesture();
            }
        }
    }

    /// Every context chart captures its footprints at the flow pane's row
    /// width `group`, collapsed panes and hidden footprint layers included:
    /// fixed-range profiles read the same ladders. No refold while the grid
    /// is unchanged.
    pub fn follow_footprint_group(self, group: Decimal) {
        for pane in self.context.iter_mut() {
            let core = pane.core_mut();
            let replay = core.series.set_footprint_group(group);
            core.apply_series_effects(replay);
        }
    }

    /// The core of the pane at `owner`, which the caller checked is there.
    fn owner_core(&mut self, owner: PaneIndex) -> Option<&mut PaneCore<P::Threads, P::Flow>> {
        self.reborrow()
            .pane_at_mut(owner)
            .map(|pane| pane.core_mut())
    }

    /// The stack, lent again for a call that consumes it.
    fn reborrow(&mut self) -> PaneStackMut<'_, P> {
        PaneStackMut {
            flow: &mut *self.flow,
            context: &mut *self.context,
        }
    }

    /// The pane on `side` beside its strategies, borrowed apart.
    pub fn pane_with_strategies<'s, D: Copy + PartialEq>(
        self,
        side: PaneSide,
        strategies: &'s mut TabStrategies<D>,
    ) -> (&'a mut P, &'s mut PaneStrategies<D>) {
        let pane = self.pane_mut(side);
        let strategies = strategies.pane_mut(pane.core().id);
        (pane, strategies)
    }

    /// Arm `form` on `drawing` through the strategies of the pane on `side`,
    /// past the region's arm check and warmed on that pane's closed bars;
    /// see [`PaneStrategies::arm`]. The cue to warm up, or why it refused.
    pub fn arm_strategy(
        self,
        side: PaneSide,
        strategies: &mut TabStrategies<DrawingId>,
        drawing: DrawingId,
        form: &StoredPreset,
        preset_label: String,
    ) -> Result<Option<Cue>, SessionError> {
        let (pane, strategies) = self.pane_with_strategies(side, strategies);
        let pane = pane.core();
        let closed = pane.series_read().closed_slots();
        strategies.arm(
            drawing,
            form,
            preset_label,
            || {
                quantick_drawings::alert_geometry::check_arm(&pane.drawings, drawing, closed)
                    .map_err(|error| SessionError::region(error.to_string()))
            },
            |depth| pane.series_read().warmup_bars(depth),
        )
    }

    /// One reading from the feed, retained by every pane so a later switch
    /// to `trades` cuts from it.
    pub fn observe_deals(self, sample: DealSample) {
        for pane in self.panes_mut() {
            pane.core_mut().series.state.observe_deals(sample);
        }
    }

    /// Retain `samples` on every pane; the panes whose bars now need a
    /// recut. Only a pane cutting by deals reads the readings now — the
    /// others replay them on their next switch, and a rebuild over a day of
    /// prints is not free. The rule read is the one the builder cuts under,
    /// never the selector: a combo mid-flick moves it a frame ahead.
    pub fn retain_deals(self, samples: &[DealSample]) -> SmallVec<[PaneIndex; MAX_CANVAS_PANES]> {
        let mut recut = SmallVec::new();
        if samples.is_empty() {
            return recut;
        }
        for (index, pane) in self.panes_mut().enumerate() {
            let state = &mut pane.core_mut().series.state;
            state.observe_deals_batch(samples);
            if state.spec().kind().needs_deal_counter() {
                recut.push(index);
            }
        }
        recut
    }

    /// Let the selector of the pane at `index` settle against the rule its
    /// series cuts under: the rule to rebuild on, once the selector held it
    /// for a second frame. `None` while it is pending, unchanged, or no pane
    /// is there.
    ///
    /// The frame between lets the frame carrying the change paint the
    /// loading overlay before a rebuild replays the tape, and a selector
    /// still moving (a dragged parameter) keeps deferring it, which
    /// debounces the rebuild to one per gesture.
    pub fn settle_spec(self, index: PaneIndex) -> Option<BarConfiguration> {
        let core = self.pane_at_mut(index)?.core_mut();
        match core.spec.settle(*core.series.state.spec()) {
            SelectionEffect::Rebuild(desired) => Some(desired),
            _ => None,
        }
    }

    /// Select `spec` on the pane at `index` against what the feed offers and
    /// what the pane's readings hold: the rule to recut on, or `None` when no
    /// pane is there or the series already cuts by it. The toolbar, the REC
    /// popover and the control plane all select through here.
    ///
    /// # Errors
    /// The selector's refusal: a rule that does not configure, or one whose
    /// input this feed or pane lacks.
    pub fn select_bar_spec(
        self,
        index: PaneIndex,
        spec: BarConfiguration,
        capabilities: FeedCapabilities,
    ) -> Result<Option<BarConfiguration>, SelectionError> {
        let Some(pane) = self.pane_at_mut(index) else {
            return Ok(None);
        };
        let core = pane.core_mut();
        let inputs = BarInputAvailability {
            traded_volume: capabilities.traded_volume,
            deal_counter: capabilities.deal_counter,
            deal_count: !core.series.state.deal_samples().is_empty(),
        };
        let effect = core.spec.update(SelectionCommand::Replace(spec), inputs)?;
        let spec = core.spec.spec();
        if effect == SelectionEffect::Unchanged && core.series.state.spec() == &spec {
            return Ok(None);
        }
        Ok(Some(spec))
    }
}

#[cfg(test)]
#[path = "pane_stack_tests.rs"]
pub(crate) mod tests;
