//! What the bars' dots must equal: one match of the whole tape.
use rust_decimal::Decimal;

use super::{BarDots, ClusterFold, DotPass, level_at, native_grouping, reach_ms};
use crate::LiquidityHistory;
use crate::grouping::{EffectiveGrouping, GroupingWindow, sweep_grouped_runs};
use crate::interaction::{cluster_aggressions, correlate_liquidity, liquidity_events};
use crate::projection::{LiveMarks, PriceWindow, ReductionFloor, VolumeDots, bar_marks};
use crate::timeline::BarTimeline;

/// The marks of `timeline`'s bars when every print and every reduction
/// `history` holds are matched in one pass.
pub(crate) fn matched_at_once(
    history: &LiquidityHistory,
    timeline: &BarTimeline,
    prices: PriceWindow,
    slots: EffectiveGrouping,
    dots: &VolumeDots,
) -> LiveMarks {
    let config = history.config();
    let coverage: Vec<_> = history.coverage_segments().cloned().collect();
    let pass = DotPass::new(history, &coverage, slots, dots);
    let (start_ms, end_ms) = (0, history.latest_ms().unwrap_or(0) + 1);
    let grouped = sweep_grouped_runs(
        history.runs_intersecting(start_ms, end_ms),
        coverage.iter(),
        slots,
        GroupingWindow {
            start_ms,
            end_ms,
            open_run_end_ms: end_ms,
            price_low: prices.low,
            price_high: prices.high,
        },
    );
    let mut events = liquidity_events(&grouped.transitions);
    let mut prints = cluster_aggressions(history.aggressions(), &coverage, slots, 0);
    correlate_liquidity(&mut events, &mut prints, reach_ms(config));
    let mut floor = ReductionFloor::new(history);
    events.retain(|event| floor.shows(event));
    let width = dots.level_width(false, native_grouping(config));
    let bars: Vec<_> = timeline.slots_between(0, i64::MAX).collect();
    let drawn = (bars.iter().enumerate())
        .filter(|(at, slot)| (bars.get(at + 1)).is_none_or(|next| next.start_ms != slot.start_ms))
        .map(|(at, slot)| {
            let last = i64::from(at + 1 == bars.len());
            let span = slot.start_ms..slot.end_ms + last;
            let mut bar = BarDots::begin((span.start, span.end), span.start);
            for print in prints
                .iter()
                .filter(|print| span.contains(&print.first_timestamp_ms))
            {
                let key: (Option<u64>, Decimal) = (print.generation, level_at(print.price, width));
                (bar.dots.entry(key))
                    .and_modify(|dot| dot.push(print.clone()))
                    .or_insert_with(|| ClusterFold::new(print.clone()));
            }
            let events: Vec<_> = (events.iter())
                .filter(|event| span.contains(&event.timestamp_ms))
                .cloned()
                .collect();
            (bar.take_dots(pass), events.into())
        });
    bar_marks(pass, timeline, prices, drawn)
}
