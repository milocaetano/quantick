//! [`IndicatorHost`] — the multi-indicator manager.
//!
//! The host owns the ordered set of active indicators (it only sees the
//! [`Indicator`] trait), converts each engine [`Bar`] to an [`IndicatorBar`]
//! once for all of them, maintains the shared `cvd` series, and isolates
//! failures: a runtime error disables only that indicator. Pure and
//! thread-free; chart worker, backtester and bot drive this same type.
//!
//! It retains the projected history (100k bars ≈ 10.4 MB, plus each bar's
//! ladder as compact rows while footprints are on and its first 2,048 prints
//! at about 25 bytes each, for scripts that read them) so
//! [`add`](IndicatorHost::add) and [`replace`](IndicatorHost::replace) can
//! replay it into a newcomer; an input change is a replace, never a mutation.

use quantick_engine::Bar;

use crate::bar::IndicatorBar;
use crate::footprint_bar::HostBar;
use crate::indicator::{Ctx, EvalError, Indicator, IndicatorDescriptor};
use crate::output::{PlotBuffer, PreviewFrame, Rgba8, resolve_bar_paint};

/// Stable handle to one hosted indicator instance. Ids are never reused
/// within a host's lifetime, so a stale id misses instead of hitting another.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct InstanceId(u64);

struct Instance {
    id: InstanceId,
    indicator: Box<dyn Indicator>,
    /// Set when a commit/preview/catch-up run failed; the host stops
    /// evaluating the instance until it is replaced or a rebuild clears it.
    error: Option<EvalError>,
    /// Latest preview frame (latest-wins; stale frames are dropped on every
    /// close and on `set_partial(None)`).
    preview: Option<PreviewFrame>,
}

/// What every hosted indicator previewed for one rung of a ladder walk.
/// Borrowed, valid until the next rung overwrites it.
pub struct PreviewsAt<'a> {
    instances: &'a [Instance],
}

impl PreviewsAt<'_> {
    /// The frame one instance previewed for this rung; `None` when the
    /// instance is in its error state.
    #[must_use]
    pub fn get(&self, id: InstanceId) -> Option<&PreviewFrame> {
        self.instances
            .iter()
            .find(|i| i.id == id)
            .and_then(|i| i.preview.as_ref())
    }

    /// Every instance's frame for this rung, in insertion (render) order.
    pub fn iter(&self) -> impl Iterator<Item = (InstanceId, Option<&PreviewFrame>)> + '_ {
        self.instances.iter().map(|i| (i.id, i.preview.as_ref()))
    }
}

#[derive(Default)]
pub struct IndicatorHost {
    instances: Vec<Instance>,
    next_id: u64,
    /// Projected history, one entry per committed (closed) bar.
    bars: Vec<IndicatorBar>,
    /// Committed cvd column (running sum of bar delta), same length as
    /// `bars` except during a preview, which pushes and pops the staged value.
    cvd: Vec<f64>,
    /// The forming bar, retained so an instance added or replaced mid-bar is
    /// previewed at once (a paused replay sends no further partial update).
    partial: Option<IndicatorBar>,
    /// The book facts kept in `bars`, under their byte cap.
    books: crate::script_flow::book::KeptBooks,
}

impl IndicatorHost {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Add an indicator, replaying the retained history into it; a replay
    /// failure lands in its error state like a live one.
    pub fn add(&mut self, indicator: Box<dyn Indicator>) -> InstanceId {
        let id = InstanceId(self.next_id);
        self.next_id += 1;
        let instance = self.replayed(id, indicator);
        self.instances.push(instance);
        id
    }

    /// Swap the implementation behind `id` (input change, script reload) and
    /// replay history into the newcomer. Returns false for an unknown id.
    pub fn replace(&mut self, id: InstanceId, indicator: Box<dyn Indicator>) -> bool {
        let Some(index) = self.instances.iter().position(|i| i.id == id) else {
            return false;
        };
        self.instances[index] = self.replayed(id, indicator);
        true
    }

    /// [`Self::replace`] by a newcomer that replays the history and previews
    /// the forming bar without failing; one that fails is dropped, and the
    /// instance behind `id` runs on untouched.
    ///
    /// # Errors
    ///
    /// The newcomer's failure.
    pub fn replace_if_sound(
        &mut self,
        id: InstanceId,
        indicator: Box<dyn Indicator>,
    ) -> Result<bool, EvalError> {
        let Some(index) = self.instances.iter().position(|i| i.id == id) else {
            return Ok(false);
        };
        let newcomer = self.replayed(id, indicator);
        if let Some(error) = newcomer.error {
            return Err(error);
        }
        self.instances[index] = newcomer;
        Ok(true)
    }

    /// `indicator` behind `id`, caught up over the retained history and
    /// previewed on the forming bar; the caller installs it.
    fn replayed(&mut self, id: InstanceId, mut indicator: Box<dyn Indicator>) -> Instance {
        let error = Self::catch_up(indicator.as_mut(), &self.bars, &self.cvd).err();
        let mut instance = Instance {
            id,
            indicator,
            error,
            preview: None,
        };
        self.preview_retained(&mut instance);
        instance
    }

    /// Remove an indicator. Returns false for an unknown id.
    pub fn remove(&mut self, id: InstanceId) -> bool {
        let before = self.instances.len();
        self.instances.retain(|i| i.id != id);
        self.instances.len() != before
    }

    /// Commit one closed bar into every healthy indicator; a failure disables
    /// only the indicator that raised it.
    pub fn push_closed_bar(&mut self, bar: &impl HostBar) {
        self.commit_bar(&bar.project());
    }

    /// Run previews against the forming bar (or clear them with `None`). Its
    /// cvd is staged onto the committed column and popped right after.
    pub fn set_partial<B: HostBar>(&mut self, partial: Option<&B>) {
        let Some(bar) = partial else {
            self.partial = None;
            for instance in &mut self.instances {
                instance.preview = None;
            }
            return;
        };
        let bar = self.partial.insert(bar.project());
        let bar_index = self.bars.len();
        let staged_cvd = self.cvd.last().copied().unwrap_or(0.0) + bar.delta();
        self.cvd.push(staged_cvd);
        let cvd = &self.cvd;
        for instance in &mut self.instances {
            Self::preview_instance(instance, bar, bar_index, cvd);
        }
        self.cvd.pop();
    }

    /// Walk a ladder of forming-bar prefixes, handing each rung's previews to
    /// `visit`, and leave the host exactly as it was found. Each rung is a real
    /// preview of a real prefix of the tape; previews touch no committed state.
    ///
    /// The ladder reaches back only to the forming bar's open: closed bars
    /// cannot be re-entered, so older instants come from the committed column.
    /// Prefixes ([`Bar::opened_by`] + [`Bar::extend`]) are expected in
    /// occurrence order, not necessarily evenly spaced.
    pub fn walk_partial_prefixes(
        &mut self,
        prefixes: &[Bar],
        mut visit: impl FnMut(&Bar, PreviewsAt<'_>),
    ) {
        if prefixes.is_empty() || self.instances.is_empty() {
            return;
        }
        // Every rung overwrites the retained forming bar; keep the real one.
        let retained = self.partial.take();
        for prefix in prefixes {
            self.set_partial(Some(prefix));
            visit(
                prefix,
                PreviewsAt {
                    instances: &self.instances,
                },
            );
        }
        // Later `preview()` reads must see the real forming bar, not the last rung.
        self.partial = retained;
        self.restore_retained_previews();
    }

    /// Re-run the retained forming bar's previews (or clear them when none).
    fn restore_retained_previews(&mut self) {
        let Some(bar) = &self.partial else {
            for instance in &mut self.instances {
                instance.preview = None;
            }
            return;
        };
        let bar_index = self.bars.len();
        let staged_cvd = self.cvd.last().copied().unwrap_or(0.0) + bar.delta();
        self.cvd.push(staged_cvd);
        let cvd = &self.cvd;
        for instance in &mut self.instances {
            Self::preview_instance(instance, bar, bar_index, cvd);
        }
        self.cvd.pop();
    }

    /// Preview the retained forming bar into one fresh instance.
    fn preview_retained(&mut self, instance: &mut Instance) {
        let Some(bar) = &self.partial else {
            return;
        };
        let bar_index = self.bars.len();
        let staged_cvd = self.cvd.last().copied().unwrap_or(0.0) + bar.delta();
        self.cvd.push(staged_cvd);
        Self::preview_instance(instance, bar, bar_index, &self.cvd);
        self.cvd.pop();
    }

    /// One instance's preview run; a failure disables only that instance.
    fn preview_instance(
        instance: &mut Instance,
        bar: &IndicatorBar,
        bar_index: usize,
        cvd: &[f64],
    ) {
        if instance.error.is_some() {
            return;
        }
        let mut ctx = Ctx { bar_index, cvd };
        match instance.indicator.preview(bar, &mut ctx) {
            Ok(frame) => instance.preview = Some(frame),
            Err(e) => {
                instance.error = Some(e);
                instance.preview = None;
            }
        }
    }

    /// Reset everything and replay `bars` from scratch (spec switch, seek,
    /// prepended history). Error states clear; a deterministic failure recurs.
    pub fn rebuild<B: HostBar>(&mut self, bars: &[B], partial: Option<&B>) {
        self.bars.clear();
        self.cvd.clear();
        for instance in &mut self.instances {
            instance.indicator.reset();
            instance.error = None;
            instance.preview = None;
        }
        self.bars.extend(bars.iter().map(HostBar::project));
        let mut cvd = 0.0;
        self.cvd.extend(self.bars.iter().map(|bar| {
            cvd += bar.delta();
            cvd
        }));
        // Each instance replays the whole history in one go, so one whose
        // runs cross to a script engine can batch them.
        for instance in &mut self.instances {
            let replayed = instance.indicator.on_close_many(&self.bars, 0, &self.cvd);
            instance.error = replayed.err();
        }
        let instances = &self.instances;
        for bar in &mut self.bars {
            crate::script_flow::kept(&mut bar.flow, |kind| {
                instances
                    .iter()
                    .any(|instance| instance.indicator.reads(kind))
            });
        }
        self.books.keep_all(&mut self.bars);
        self.set_partial(partial);
    }

    fn commit_bar(&mut self, bar: &IndicatorBar) {
        let bar_index = self.bars.len();
        // The forming bar is now closed; nothing may preview against it.
        self.partial = None;
        let mut kept = bar.clone();
        let instances = &self.instances;
        crate::script_flow::kept(&mut kept.flow, |kind| {
            instances
                .iter()
                .any(|instance| instance.indicator.reads(kind))
        });
        self.bars.push(kept);
        self.books.keep_newest(&mut self.bars);
        let prev = self.cvd.last().copied().unwrap_or(0.0);
        self.cvd.push(prev + bar.delta());
        let cvd = &self.cvd;
        for instance in &mut self.instances {
            // A close invalidates any forming-bar preview, error or not.
            instance.preview = None;
            if instance.error.is_some() {
                continue;
            }
            let mut ctx = Ctx { bar_index, cvd };
            if let Err(e) = instance.indicator.on_close(bar, &mut ctx) {
                instance.error = Some(e);
            }
        }
    }

    /// Replay retained history into a fresh indicator with exactly the per-bar
    /// cvd prefix each live commit saw, so it matches one added at bar zero.
    fn catch_up(
        indicator: &mut dyn Indicator,
        bars: &[IndicatorBar],
        cvd: &[f64],
    ) -> Result<(), EvalError> {
        indicator.reset();
        indicator.on_close_many(bars, 0, cvd)
    }

    fn instance(&self, id: InstanceId) -> Option<&Instance> {
        self.instances.iter().find(|i| i.id == id)
    }

    /// Ids of the hosted indicators, in insertion (render) order.
    pub fn ids(&self) -> impl Iterator<Item = InstanceId> + '_ {
        self.instances.iter().map(|i| i.id)
    }

    #[must_use]
    pub fn indicator_count(&self) -> usize {
        self.instances.len()
    }

    /// The order-flow data kinds indicator `id` reads.
    #[must_use]
    pub fn reads(&self, id: InstanceId) -> Vec<&'static str> {
        let Some(instance) = self.instance(id) else {
            return Vec::new();
        };
        let reads = |kind: &&'static str| instance.indicator.reads(kind);
        crate::script_flow::kind_names().filter(reads).collect()
    }

    #[must_use]
    pub fn descriptor(&self, id: InstanceId) -> Option<&IndicatorDescriptor> {
        self.instance(id).map(|i| i.indicator.descriptor())
    }

    /// Committed plot columns of one instance (kept after a failure).
    #[must_use]
    pub fn plots(&self, id: InstanceId) -> Option<&PlotBuffer> {
        self.instance(id).map(|i| i.indicator.plots())
    }

    #[must_use]
    pub fn error(&self, id: InstanceId) -> Option<&EvalError> {
        self.instance(id).and_then(|i| i.error.as_ref())
    }

    /// Whether any hosted indicator paints candles; lets a renderer skip the
    /// per-bar lookup.
    #[must_use]
    pub fn paints_any(&self) -> bool {
        self.instances
            .iter()
            .any(|i| i.indicator.plots().paints_any())
    }

    /// The candle paint requested for one committed bar, resolved across
    /// every hosted indicator by [`resolve_bar_paint`]. Failed instances are
    /// not skipped: their committed rows are real, as in
    /// [`plots`](IndicatorHost::plots).
    #[must_use]
    pub fn bar_paint(&self, row: usize) -> Option<Rgba8> {
        resolve_bar_paint(
            self.instances
                .iter()
                .map(|i| i.indicator.plots().bar_paint(row)),
        )
    }

    /// The candle paint for the forming bar from the latest preview frames,
    /// resolved by the same rule. Failed instances have no preview.
    #[must_use]
    pub fn forming_paint(&self) -> Option<Rgba8> {
        resolve_bar_paint(
            self.instances
                .iter()
                .map(|i| i.preview.as_ref().and_then(|frame| frame.paint)),
        )
    }

    /// Latest preview frame of one instance, if a bar is forming.
    #[must_use]
    pub fn preview(&self, id: InstanceId) -> Option<&PreviewFrame> {
        self.instance(id).and_then(|i| i.preview.as_ref())
    }

    #[must_use]
    pub fn bar_count(&self) -> usize {
        self.bars.len()
    }

    /// The committed shared cvd column (one value per committed bar).
    #[must_use]
    pub fn cvd(&self) -> &[f64] {
        &self.cvd
    }

    /// Change counter of one instance's script drawings (`None`: draws none).
    /// Cheap; the worker polls it to decide when to re-publish.
    #[must_use]
    pub fn objects_revision(&self, id: InstanceId) -> Option<u64> {
        self.instance(id)
            .and_then(|i| i.indicator.objects())
            .map(crate::objects::ObjectStore::revision)
    }

    #[must_use]
    pub fn objects_snapshot(&self, id: InstanceId) -> Option<crate::objects::ObjectSnapshot> {
        self.instance(id)
            .and_then(|i| i.indicator.objects())
            .map(crate::objects::ObjectStore::snapshot)
    }
}
