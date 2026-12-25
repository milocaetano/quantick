#![allow(clippy::unwrap_used, clippy::expect_used)]

use super::*;
use crate::pane_series::PaneSeriesRead;
use crate::state::{BarSpec, ChartState, SpecSelector};
use quantick_engine::{Side, Trade};
use quantick_indicators::script_flow::{Prints, PrintsMissing};
use rust_decimal::Decimal;

const START_MS: i64 = 1_700_000_000_000;

/// Forty prints with uneven sizes and prices, some stamped a millisecond
/// apart and two arriving late.
fn tape() -> Vec<Trade> {
    (0..40_u64)
        .map(|id| {
            let late = if id % 13 == 7 { -1_500 } else { 0 };
            Trade {
                agg_id: id,
                timestamp_ms: START_MS + id as i64 * 700 + late,
                price: Decimal::from(100 + (id * 7 % 5) as i64),
                quantity: Decimal::new(5 + (id % 4) as i64 * 5, 1),
                side: if id % 3 == 0 { Side::Sell } else { Side::Buy },
            }
        })
        .collect()
}

/// The bar the prints at `positions` fold to, in arrival order.
fn folded(trades: &[Trade], (span, skipped): (Range<usize>, &[usize])) -> Option<Bar> {
    let mut prints = span
        .filter(|at| !skipped.contains(at))
        .map(|at| &trades[at]);
    let mut bar = Bar::opened_by(prints.next()?);
    prints.for_each(|trade| bar.extend(trade));
    Some(bar)
}

fn specs() -> [BarSpec; 3] {
    [
        BarSpec::Tick(3),
        BarSpec::Time(5_000),
        BarSpec::Volume(Decimal::new(25, 1)),
    ]
}

#[test]
fn every_bar_folds_back_from_exactly_its_own_prints() {
    let trades = tape();
    for spec in specs() {
        let mut state = ChartState::new(spec);
        state.ingest_backfill(&trades);
        let ranges = state.print_ranges();
        assert!(state.bars().len() > 2, "{spec:?} cuts several bars");
        for (index, bar) in state.bars().iter().enumerate() {
            let positions = ranges.closed(index).expect("every closed bar has prints");
            assert_eq!(
                folded(&trades, positions).as_ref(),
                Some(bar),
                "{spec:?} bar {index}"
            );
        }
        let forming = ranges.forming(trades.len());
        assert_eq!(
            folded(&trades, forming),
            state.partial().cloned(),
            "{spec:?}"
        );
    }
}

#[test]
fn live_ingest_and_a_rebuild_give_the_same_ranges() {
    let trades = tape();
    for spec in specs() {
        let mut live = ChartState::new(spec);
        trades.iter().for_each(|trade| live.ingest_live(trade));
        let mut rebuilt = ChartState::new(BarSpec::Tick(1));
        rebuilt.ingest_backfill(&trades);
        rebuilt.print_ranges_mut().note_gaps(&[(1, 2)], None);
        rebuilt.set_spec(spec);
        assert_eq!(
            rebuilt.print_ranges().gaps(),
            [(1, 2)],
            "gaps outlive a rebuild"
        );
        live.print_ranges_mut().note_gaps(&[(1, 2)], None);
        assert_eq!(live.print_ranges(), rebuilt.print_ranges(), "{spec:?}");
    }
}

#[test]
fn ladders_on_or_off_leave_the_ranges_alone() {
    let trades = tape();
    let mut state = ChartState::new(BarSpec::Tick(3));
    state.ingest_backfill(&trades);
    let before = state.print_ranges().clone();
    state.set_footprint_enabled(true);
    assert_eq!(state.print_ranges(), &before);
    state.set_footprint_enabled(false);
    assert_eq!(state.print_ranges(), &before);
}

fn bar_of(count: u64) -> Bar {
    Bar {
        trade_count: count,
        ..quantick_engine::test_support::flat_bar(0, 1)
    }
}

#[test]
fn an_uncounted_print_belongs_to_no_bar() {
    let mut ranges = PrintRanges::default();
    // Prints 0 and 1 before any reading; 2 opens a bar; 3 falls in a
    // counter silence inside it; 4 closes it with 2 and itself.
    ranges.observe(0, true, false, &[]);
    ranges.observe(1, true, false, &[]);
    ranges.observe(2, false, true, &[]);
    ranges.observe(3, true, true, &[]);
    assert_eq!(ranges.forming(4), (2..4, &[3][..]));
    ranges.observe(4, false, false, &[bar_of(2)]);
    assert_eq!(ranges.closed(0), Some((2..5, &[3][..])));
    assert_eq!(ranges.forming(5), (5..5, &[][..]));
}

#[test]
fn a_bar_reads_its_prints_and_whether_a_gap_touches_it() {
    let trades = tape();
    let mut state = ChartState::new(BarSpec::Tick(10));
    state.print_ranges_mut().want(true);
    state.ingest_backfill(&trades);
    // A silence between two prints of bar 1.
    let (gap_from, gap_to) = (trades[15].timestamp_ms, trades[16].timestamp_ms);
    state
        .print_ranges_mut()
        .note_gaps(&[(gap_from, gap_to)], None);
    let spec = SpecSelector::new(BarSpec::Tick(10));
    let prefix = [quantick_engine::test_support::flat_bar(0, 1)];
    let series = PaneSeriesRead {
        history_prefix: &prefix,
        state: &state,
        spec: &spec,
    };
    let bars = series.closed_footprint_bars();
    let gaps: Vec<_> = bars.iter().map(|bar| bar.flow.gap).collect();
    assert_eq!(
        gaps,
        [None, Some(false), Some(true), Some(false), Some(false)]
    );
    assert_eq!(bars[0].flow.prints, Prints::Missing(PrintsMissing::Candle));
    let Prints::Given(prints) = &bars[1].flow.prints else {
        panic!("an engine bar gives its prints");
    };
    assert_eq!(prints.total, 10);
    assert_eq!(prints.time[0], START_MS as f64);
    assert!(
        prints.time.windows(2).all(|pair| pair[0] <= pair[1]),
        "time order"
    );
    assert_eq!(series.footprint_bar(1), bars[2]);
}

#[test]
fn a_history_recut_takes_the_gaps_held_at_install_and_recuts_the_ranges() {
    let trades = tape();
    let mut state = ChartState::new(BarSpec::Tick(3));
    state.ingest_backfill(&trades[20..]);
    let older = std::sync::Arc::new(trades[..20].to_vec());
    let rebuild = state.history_rebuild(vec![older]);
    // A gap marked while the recut runs.
    state.print_ranges_mut().note_gaps(&[(1, 2)], None);
    let mut recut = rebuild.run(|| false).expect("not cancelled");
    recut.advance_history_revision(&state);
    let mut whole = ChartState::new(BarSpec::Tick(3));
    whole.ingest_backfill(&trades);
    whole.print_ranges_mut().note_gaps(&[(1, 2)], None);
    assert_eq!(recut.print_ranges(), whole.print_ranges());
}

#[test]
fn without_a_reader_no_prints_are_built_and_the_gap_is_still_known() {
    let trades = tape();
    let mut state = ChartState::new(BarSpec::Tick(10));
    state.ingest_backfill(&trades);
    state
        .print_ranges_mut()
        .note_gaps(&[(trades[15].timestamp_ms, trades[16].timestamp_ms)], None);
    let spec = SpecSelector::new(BarSpec::Tick(10));
    let series = PaneSeriesRead {
        history_prefix: &[],
        state: &state,
        spec: &spec,
    };
    let bar = series.footprint_bar(1);
    assert_eq!(bar.flow.prints, Prints::Missing(PrintsMissing::NotGiven));
    assert_eq!(bar.flow.gap, Some(true));
}

#[test]
fn a_bar_older_than_the_gaps_still_kept_reads_an_unknown_gap() {
    let trades = tape();
    let mut state = ChartState::new(BarSpec::Tick(10));
    state.ingest_backfill(&trades);
    // Older gaps fell off; the list is whole from bar 2's closing print.
    let whole = state.trades()[29].timestamp_ms;
    state.print_ranges_mut().note_gaps(
        &[(trades[5].timestamp_ms, trades[6].timestamp_ms)],
        Some(whole),
    );
    let spec = SpecSelector::new(BarSpec::Tick(10));
    let series = PaneSeriesRead {
        history_prefix: &[],
        state: &state,
        spec: &spec,
    };
    let gaps: Vec<_> = (0..4)
        .map(|index| series.footprint_bar(index).flow.gap)
        .collect();
    // Bar 0 holds a kept gap; bars 1 and 2 begin before the list is whole.
    assert_eq!(gaps, [Some(true), None, None, Some(false)]);
}
