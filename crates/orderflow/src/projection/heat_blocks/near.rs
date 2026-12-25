//! The reductions of a closed bar that can be drawn: near a print, or big
//! enough without one.
//!
//! Contract: matching what [`NearPrints::of`] keeps draws what matching every
//! reduction of the bar does. A reduction with no print of its side and row
//! within reach takes nothing from any print, and [`ReductionFloor`] hides it
//! unless it is kept here. A full book reduces thousands of times more often
//! than it trades, so a window is matched anew at the cost of its prints. A
//! bar is asked once: its last reductions, which a print of the next bar can
//! reach, are all kept, and only a print that comes late to it asks again.
//! Prints evicted since only leave more than is needed. Owner:
//! [`HeatBlocks::assemble`](super::HeatBlocks).

use std::collections::BTreeMap;
use std::sync::Arc;

use super::{BarKey, ColourKey, HeatAsk, HeatBlock};
use crate::LiquidityHistory;
use crate::interaction::{LiquidityEvent, cluster_aggressions, matchable};
use crate::projection::ReductionFloor;

/// The kept bars' reductions, by bar span.
#[derive(Debug, Default)]
pub(super) struct NearPrints {
    /// What a reduction's size is judged on.
    colour: Option<ColourKey>,
    bars: BTreeMap<BarKey, (Arc<HeatBlock>, Arc<Vec<LiquidityEvent>>)>,
    recorded: u64,
}

impl NearPrints {
    /// Forget what prints or settings changed since the last build.
    pub(super) fn refresh(&mut self, ask: &HeatAsk<'_>) {
        let colour = Some(ColourKey::of(ask.history, ask.epoch));
        if self.colour != colour {
            self.bars.clear();
            self.colour = colour;
        }
        match late_from_ms(ask.history, &mut self.recorded) {
            Some(late) => (self.bars).retain(|(_, end), _| *end <= late),
            None => self.bars.clear(),
        }
    }

    /// Keep only the bars `blocks` keep.
    pub(super) fn keep_blocks(&mut self, blocks: &BTreeMap<BarKey, Arc<HeatBlock>>) {
        (self.bars)
            .retain(|key, (of, _)| (blocks.get(key)).is_some_and(|block| Arc::ptr_eq(of, block)));
    }

    /// Those of `block`, the bar opening at `open_ms`.
    pub(super) fn of(
        &mut self,
        ask: &HeatAsk<'_>,
        open_ms: i64,
        block: &Arc<HeatBlock>,
    ) -> Arc<Vec<LiquidityEvent>> {
        let key = (open_ms, block.end_ms);
        if let Some((kept, near)) = self.bars.get(&key)
            && Arc::ptr_eq(kept, block)
        {
            return Arc::clone(near);
        }
        let reach = reach_ms(ask);
        let (from_ms, to_ms) = (open_ms.saturating_sub(reach), block.end_ms);
        let next_ms = to_ms.saturating_sub(reach);
        let prints = (ask.history.aggressions_between(from_ms, None))
            .filter(|print| print.timestamp_ms >= from_ms && print.timestamp_ms < to_ms);
        let clusters = cluster_aggressions(prints, ask.coverage, ask.grouping, 0);
        let reached = matchable(&clusters, reach);
        let mut floor = ReductionFloor::new(ask.history);
        let near: Vec<LiquidityEvent> = (block.events.iter())
            .filter(|event| event.timestamp_ms >= next_ms || floor.shows(event) || reached(event))
            .cloned()
            .collect();
        let near = Arc::new(near);
        self.bars
            .insert(key, (Arc::clone(block), Arc::clone(&near)));
        near
    }
}

/// How far a print can be from a reduction it is matched with: the match's
/// own reach, from a cluster that begins or ends elsewhere than the print.
fn reach_ms(ask: &HeatAsk<'_>) -> i64 {
    let config = ask.history.config();
    (config.liquidity_correlation_ms.max(0)).saturating_add(config.bubble_cluster_ms.max(0))
}

/// The earliest print recorded since `recorded` prints were, which is brought
/// up to date; `i64::MAX` when none was, `None` when that is not known.
pub(super) fn late_from_ms(history: &LiquidityHistory, recorded: &mut u64) -> Option<i64> {
    let now = history.counters().aggressions_recorded;
    let fresh = now.checked_sub(std::mem::replace(recorded, now));
    let kept = history.aggression_count();
    let fresh = (fresh.and_then(|fresh| usize::try_from(fresh).ok())).filter(|at| *at <= kept)?;
    let late = history.aggressions().skip(kept - fresh);
    Some((late.map(|print| print.timestamp_ms).min()).unwrap_or(i64::MAX))
}
