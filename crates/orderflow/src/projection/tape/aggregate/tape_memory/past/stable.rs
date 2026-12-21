//! Stable native panes own one factual display history across navigation.

use std::collections::BTreeSet;
use std::sync::Arc;

use super::super::{native_facts, same_native_fact, window_start};
use super::{BlockInputs, PastTapeMemory, by_window, settle_block};
use crate::projection::constants::MAX_PAST_BLOCKS;
use crate::projection::{
    AggressionPrimitive, HeatmapProjection, PastTape, TapeDotFrame, TapeDotMemory, TapeDotView,
};

/// The span, width and facts a held tape was reconciled from. Panning
/// inside the span, a republication of the same facts, or an eviction
/// before the span needs no second reconciliation; a pan back onto a bucket
/// the offscreen budget dropped does.
#[derive(Debug)]
pub(super) struct Source {
    /// Whose facts were reconciled: a projection with the same facts
    /// ([`same_facts`]) is the same revision.
    projection: Arc<HeatmapProjection>,
    /// The eviction horizon inside the span; `None` before it.
    evicted: Option<i64>,
    from_ms: i64,
    until_ms: i64,
    /// The view's width the groups were settled at: a zoom settles again.
    window_ms: i64,
    /// Buckets the offscreen budget dropped since.
    trimmed: BTreeSet<i64>,
}

/// Whether two fact lists reconcile the same: equal but for where they were
/// drawn.
fn same_facts(before: &[AggressionPrimitive], after: &[AggressionPrimitive]) -> bool {
    before.len() == after.len()
        && before
            .iter()
            .zip(after)
            .all(|(before, after)| same_native_fact(before, after))
}

impl PastTapeMemory {
    /// Move the drawn live history here for a stable native pane; it returns
    /// through [`Self::resume_live`].
    pub fn hold_live(&mut self, mut memory: TapeDotMemory) {
        if self.stable_block_ms.is_none() {
            self.stable_block_ms = memory.epoch.map(|epoch| epoch.window_ms.max(1));
        }
        memory.frozen = true;
        memory.retained_bucket_ms = self.stable_block_ms;
        self.blocks.clear();
        self.stable_source = None;
        self.stable = Some(memory);
    }

    /// Return the same display history, including groups first seen in the
    /// past, so live projection cannot build a competing partition.
    pub fn resume_live(&mut self) -> Option<TapeDotMemory> {
        self.stable_source = None;
        self.stable.take().map(|mut memory| {
            memory.frozen = false;
            memory.ingested = None;
            memory
        })
    }

    pub(super) fn project_stable(
        &mut self,
        facts: &[AggressionPrimitive],
        tape: &PastTape,
        view: TapeDotView,
        mut inputs: BlockInputs<'_>,
    ) -> TapeDotFrame {
        if self
            .epoch
            .is_some_and(|epoch| epoch.dot_window_ms != view.dot_window_ms)
        {
            self.clear();
        }
        let bucket_ms = *self.stable_block_ms.get_or_insert(tape.block_ms);
        self.epoch = Some(inputs.epoch);
        let evicted = view.evicted_through_ms.max(
            tape.retained_from_ms
                .map(|from| window_start(from, view.dot_window_ms).saturating_sub(1)),
        );
        inputs.evicted_through_ms = evicted;
        let in_span = evicted.filter(|horizon| *horizon >= tape.from_ms);
        // A group keyed by its first print's bucket can reach one bucket in
        // from either side.
        let first = view
            .now_ms
            .saturating_sub(view.window_ms)
            .div_euclid(bucket_ms);
        let visible = first.saturating_sub(1)..=view.now_ms.div_euclid(bucket_ms).saturating_add(1);
        let unchanged = match self.stable_source.as_mut() {
            Some(source)
                if (
                    source.from_ms,
                    source.until_ms,
                    source.window_ms,
                    source.evicted,
                ) == (tape.from_ms, tape.until_ms, view.window_ms, in_span)
                    && source.trimmed.range(visible).next().is_none()
                    && (Arc::ptr_eq(&source.projection, &tape.projection)
                        || same_facts(
                            &source.projection.aggressions,
                            &tape.projection.aggressions,
                        )) =>
            {
                source.projection = Arc::clone(&tape.projection);
                true
            }
            _ => false,
        };
        let memory = self.stable.get_or_insert_with(TapeDotMemory::default);
        memory.epoch = Some(view);
        memory.frozen = true;
        memory.ingested = None;
        memory.retained_ms = bucket_ms
            .saturating_mul(MAX_PAST_BLOCKS as i64)
            .max(view.window_ms);
        memory.retained_bucket_ms = Some(bucket_ms);
        // Ownership is keyed on native facts, not the worker's fetch blocks;
        // only changed facts refresh their exact quantities.
        if !unchanged {
            self.reconciliations += 1;
            let mut incoming = native_facts(
                facts,
                TapeDotView {
                    now_ms: tape.until_ms,
                    window_ms: tape.until_ms.saturating_sub(tape.from_ms),
                    evicted_through_ms: evicted,
                    ..view
                },
            );
            memory.replace_facts(&mut incoming, evicted, None, true);
            let unowned: Vec<_> = incoming.into_values().cloned().collect();
            let unowned = by_window(&unowned, view.dot_window_ms);
            let first = tape.from_ms.div_euclid(tape.block_ms);
            let last = tape.until_ms.saturating_sub(1).div_euclid(tape.block_ms);
            for index in first..=last {
                let start = index.saturating_mul(tape.block_ms);
                let end = start.saturating_add(tape.block_ms);
                if start >= tape.from_ms && end <= tape.until_ms {
                    memory
                        .settled
                        .extend(settle_block(&unowned, start, end, &inputs));
                }
            }
            self.stable_source = Some(Source {
                projection: Arc::clone(&tape.projection),
                evicted: in_span,
                from_ms: tape.from_ms,
                until_ms: tape.until_ms,
                window_ms: view.window_ms,
                trimmed: BTreeSet::new(),
            });
        }
        let trimmed = memory.trim_history(view, !unchanged);
        if let Some(source) = self.stable_source.as_mut() {
            source.trimmed.extend(trimmed);
        }
        memory.draw_retained(
            &[],
            view,
            inputs.sizing,
            inputs.bubbles,
            inputs.opening_bursts,
        )
    }
}

fn buckets(memory: &TapeDotMemory, block_ms: i64) -> BTreeSet<i64> {
    memory
        .settled
        .iter()
        .chain(&memory.frontier)
        .map(|group| group.mark.first_timestamp_ms.div_euclid(block_ms))
        .collect()
}

pub(super) fn bucket_count(memory: &TapeDotMemory, block_ms: i64) -> usize {
    buckets(memory, block_ms).len()
}

/// Drops the farthest offscreen buckets past the budget and names them.
pub(super) fn trim(memory: &mut TapeDotMemory, block_ms: i64, view: TapeDotView) -> Vec<i64> {
    let first = view
        .now_ms
        .saturating_sub(view.window_ms)
        .div_euclid(block_ms);
    let last = view.now_ms.div_euclid(block_ms);
    let visible: BTreeSet<_> = memory
        .settled
        .iter()
        .chain(&memory.frontier)
        .filter(|group| {
            group.visible_at(view.now_ms, view.window_ms)
                && group.mean_ms() <= rust_decimal::Decimal::from(view.now_ms)
        })
        .map(|group| group.mark.first_timestamp_ms.div_euclid(block_ms))
        .collect();
    let mut held: BTreeSet<_> = buckets(memory, block_ms)
        .difference(&visible)
        .copied()
        .collect();
    let mut trimmed = Vec::new();
    while held.len() > MAX_PAST_BLOCKS {
        let (Some(&oldest), Some(&newest)) = (held.first(), held.last()) else {
            break;
        };
        let far = if first.saturating_sub(oldest) >= newest.saturating_sub(last) {
            oldest
        } else {
            newest
        };
        held.remove(&far);
        trimmed.push(far);
        memory
            .settled
            .retain(|group| group.mark.first_timestamp_ms.div_euclid(block_ms) != far);
        memory
            .frontier
            .retain(|group| group.mark.first_timestamp_ms.div_euclid(block_ms) != far);
    }
    trimmed
}
