use super::*;
use quantick_engine::Side;
use quantick_engine::bar_registry::definitions::TICK;
use quantick_engine::test_support::dec;

fn trade(agg_id: u64) -> Trade {
    Trade {
        agg_id,
        timestamp_ms: 1000 + agg_id as i64 * 100,
        price: dec("100"),
        quantity: dec("1.0"),
        side: Side::Buy,
    }
}

/// An anchor price converts with its floor; one with no `Decimal` is
/// `None`, so the region holds fire instead of resting at a made-up 1.
#[test]
fn an_anchor_price_converts_or_reports_none_never_a_made_up_price() {
    for (row, x, expected) in [
        ("a price", 101.25, Some(dec("101.25"))),
        ("below the floor", -3.0, Some(dec("0.00000001"))),
        ("not a number", f64::NAN, None),
        ("infinite", f64::INFINITY, None),
        ("past Decimal's range", 1e30, None),
    ] {
        assert_eq!(dec_from_f64(x), expected, "{row}");
    }
}

/// A print at `price`, with everything else fixed — these tests are about
/// the price grid and nothing else.
fn print_at(agg_id: u64, price: &str) -> Trade {
    Trade {
        agg_id,
        timestamp_ms: 1000 + agg_id as i64 * 100,
        price: dec(price),
        quantity: dec("1.0"),
        side: Side::Buy,
    }
}

#[test]
fn the_last_price_is_the_forming_close_else_the_last_closed_one() {
    use crate::market_fold::last_price;
    let mut chart = ChartState::new(TICK.of(2));
    assert_eq!(last_price(&chart), None, "an empty chart");
    chart.ingest_live(&print_at(0, "100"));
    assert_eq!(last_price(&chart), Some(100.0), "the forming bar");
    chart.ingest_live(&print_at(1, "101"));
    assert!(chart.partial().is_none(), "the second print closes the bar");
    assert_eq!(last_price(&chart), Some(101.0), "the closed bar");
}

#[test]
fn a_chart_names_the_grid_its_own_tape_prints_on() {
    // B3's mini index moves in five-point steps. Nothing states that here:
    // the chart is told only the prints, exactly as a market replay tells
    // it, and the grid is what it works out.
    let mut chart = ChartState::new(TICK.of(1000));
    for (i, price) in [
        "174565", "174570", "174560", "174570", "174585", "174580", "174570", "174575", "174590",
        "174585",
    ]
    .iter()
    .enumerate()
    {
        chart.ingest_live(&print_at(i as u64, price));
    }
    assert_eq!(chart.tape_price_step(), Some(dec("5")));
}

#[test]
fn a_chart_names_the_price_its_tape_trades_at_and_then_holds_still() {
    // The other half of sizing a row. A tick is a true fact about an
    // instrument and still a useless row where the price dwarfs it, so the
    // rule needs the magnitude too — and it has to hold still, because
    // every change to it re-buckets and re-folds every retained ladder.
    let mut chart = ChartState::new(TICK.of(1000));
    assert_eq!(chart.tape_reference_price(), None, "nothing has printed");

    chart.ingest_live(&print_at(0, "80000"));
    assert_eq!(chart.tape_reference_price(), Some(dec("80000")));

    // A session that runs to a very different price is still the same
    // market at the same magnitude, and re-grouping it mid-session would
    // be a refold that says almost nothing new.
    for (i, price) in ["81000", "84000", "88000"].iter().enumerate() {
        chart.ingest_live(&print_at(i as u64 + 1, price));
    }
    assert_eq!(
        chart.tape_reference_price(),
        Some(dec("80000")),
        "the magnitude drifted with the tape instead of holding at the first print",
    );
}

#[test]
fn backfilled_history_names_the_price_as_well_as_the_grid() {
    // History arrives as one batch before the first live print, and it is
    // what a chart's very first screen is drawn from. A magnitude learned
    // only from live prints would size that screen from nothing.
    let mut chart = ChartState::new(TICK.of(1000));
    chart.ingest_backfill(&[print_at(0, "140000"), print_at(1, "140005")]);
    assert_eq!(chart.tape_reference_price(), Some(dec("140000")));
}

#[test]
fn a_chart_that_has_not_been_told_enough_names_nothing() {
    // Silence is not an answer of "fine" — a caller sizing rows from this
    // has to keep what it had, and that only works if it can tell the two
    // apart.
    let mut chart = ChartState::new(TICK.of(1000));
    assert_eq!(chart.tape_price_step(), None);
    for i in 0..20 {
        chart.ingest_live(&print_at(i, "174565"));
    }
    assert_eq!(
        chart.tape_price_step(),
        None,
        "a run of prints at one price shows no distance and so no grid",
    );
}

#[test]
fn backfilled_history_names_the_grid_as_well_as_live_prints_do() {
    // History arrives as one batch before the first live print. A chart
    // that only learned the grid from live prints would draw its first
    // screen — the whole backfill — on the wrong rows.
    let mut chart = ChartState::new(TICK.of(1000));
    let history: Vec<Trade> = [
        "5216.0", "5216.5", "5217.0", "5216.5", "5215.5", "5217.5", "5218.0", "5217.0", "5216.0",
        "5215.5",
    ]
    .iter()
    .enumerate()
    .map(|(i, price)| print_at(i as u64, price))
    .collect();
    chart.ingest_backfill(&history);
    assert_eq!(chart.tape_price_step(), Some(dec("0.5")));
}

#[test]
fn backfill_and_live_go_through_the_same_builder() {
    let mut s = ChartState::new(TICK.of(2));
    s.ingest_backfill(&[trade(1), trade(2), trade(3)]);
    assert_eq!(s.bars().len(), 1);
    assert_eq!(s.backfill_boundary(), Some(1));

    s.ingest_live(&trade(4));
    assert_eq!(s.bars().len(), 2);
    assert_eq!(s.backfill_boundary(), Some(1), "boundary does not move");
}

#[test]
fn switching_bar_type_rebuilds_from_retained_trades() {
    let mut s = ChartState::new(TICK.of(2));
    let trades: Vec<Trade> = (1..=6).map(trade).collect();
    s.ingest_backfill(&trades); // tick(2): 6 trades -> 3 bars
    assert_eq!(s.bars().len(), 3);

    s.set_spec(TICK.of(3)); // rebuild: 6 trades -> 2 bars
    assert_eq!(s.bars().len(), 2);
    assert_eq!(
        s.backfill_boundary(),
        Some(2),
        "all six are backfill -> boundary at the end"
    );
}

#[test]
fn timeline_revision_tracks_ingest_prepend_and_rebuilds() {
    let mut state = ChartState::new(TICK.of(2));
    assert_eq!(state.timeline_revision(), 0);

    state.ingest_backfill(&(5..=8).map(trade).collect::<Vec<_>>());
    assert_eq!(state.timeline_revision(), 1);
    state.ingest_live(&trade(9));
    assert_eq!(state.timeline_revision(), 2);
    state.prepend_history(&(1..=4).map(trade).collect::<Vec<_>>());
    assert_eq!(state.timeline_revision(), 3);

    state.set_spec(TICK.of(2));
    assert_eq!(state.timeline_revision(), 3, "an unchanged spec is a no-op");
    state.set_spec(TICK.of(3));
    assert_eq!(state.timeline_revision(), 4);
}

/// The series identity is the *narrow* question — "were the bars and
/// ladders a fold reads rebuilt?" — and it has to stay narrow. Live
/// ingest only appends, so neither a print nor a bar closing on the right
/// edge changes a bar that a range already folded; a consumer keeping that
/// fold must not be told otherwise, or a long range restarts on every tick
/// and never finishes.
#[test]
fn series_revision_ignores_prints_and_closes_and_tracks_rebuilds() {
    let mut state = ChartState::new(TICK.of(2));
    assert_eq!(state.series_revision(), 0);

    // Two trades: the first opens the forming bar, the second closes it.
    // Neither rewrites a bar that was already there.
    state.ingest_live(&trade(1));
    state.ingest_live(&trade(2));
    assert_eq!(state.bars().len(), 1, "a bar did close");
    assert_eq!(
        state.series_revision(),
        0,
        "appending never rewrites what was already folded"
    );
    assert_eq!(
        state.timeline_revision(),
        2,
        "the timeline moved on both prints all the same"
    );

    // Every way the series is genuinely rebuilt does move it.
    state.ingest_backfill(&(5..=8).map(trade).collect::<Vec<_>>());
    assert_eq!(state.series_revision(), 1, "the backfill rebuilt the bars");
    state.prepend_history(&(3..=4).map(trade).collect::<Vec<_>>());
    assert_eq!(state.series_revision(), 2, "so does a prepended page");
    state.set_spec(TICK.of(3));
    assert_eq!(state.series_revision(), 3, "and a new bar rule");
    state.set_spec(TICK.of(3));
    assert_eq!(state.series_revision(), 3, "an unchanged spec is a no-op");
    state.set_footprint_enabled(true);
    assert_eq!(
        state.series_revision(),
        4,
        "switching the ladders on rebuilds them, which is a fold's inputs"
    );
    state.set_footprint_group(dec("2"));
    assert_eq!(state.series_revision(), 5, "and so does a refold");
}

#[test]
fn boundary_is_recomputed_across_a_switch() {
    let mut s = ChartState::new(TICK.of(2));
    s.ingest_backfill(&[trade(1), trade(2), trade(3)]); // 1 bar + partial
    s.ingest_live(&trade(4)); // closes bar 2 (backfill 3 + live 4)
    assert_eq!(s.bars().len(), 2);
    assert_eq!(s.backfill_boundary(), Some(1));

    // tick(4): 4 trades -> 1 bar. The first 3 (backfill) close 0 bars.
    s.set_spec(TICK.of(4));
    assert_eq!(s.bars().len(), 1);
    assert_eq!(s.backfill_boundary(), Some(0));
}

#[test]
fn prepend_history_adds_older_bars_and_keeps_boundary() {
    let mut s = ChartState::new(TICK.of(2));
    s.ingest_backfill(&[trade(5), trade(6), trade(7), trade(8)]); // 2 bars
    s.ingest_live(&trade(9)); // opens a partial, still 2 closed bars
    assert_eq!(s.bars().len(), 2);
    assert_eq!(s.backfill_boundary(), Some(2));

    // Pull in the four older trades 1..=4.
    let added = s.prepend_history(&[trade(1), trade(2), trade(3), trade(4)]);
    // tick(2) over 1..=8 backfill = 4 closed bars; trade 9 is the partial.
    assert_eq!(s.bars().len(), 4);
    assert_eq!(added, 2, "two net bars were prepended");
    assert_eq!(
        s.backfill_boundary(),
        Some(4),
        "all eight retained backfill trades are history"
    );
}

#[test]
fn prepend_empty_history_is_a_noop() {
    let mut s = ChartState::new(TICK.of(2));
    s.ingest_backfill(&[trade(1), trade(2)]);
    let before = s.bars().len();
    let added = s.prepend_history(&[]);
    assert_eq!(added, 0);
    assert_eq!(s.bars().len(), before);
}

/// Bar indices mean a different thing per spec; market time does not. This
/// is the lookup that carries the user's position across a rebuild.
#[test]
fn a_slot_is_found_by_the_market_time_it_shows() {
    let mut s = ChartState::new(TICK.of(2));
    // trade(n) is stamped at 1000 + n*100, so tick(2) bars open at 1100,
    // 1300, 1500 and the partial (trade 7) at 1700.
    let trades: Vec<Trade> = (1..=7).map(trade).collect();
    s.ingest_backfill(&trades);
    assert_eq!(s.bars().len(), 3);
    assert!(s.partial().is_some());

    assert_eq!(s.slot_open_time(0), Some(1100));
    assert_eq!(s.slot_open_time(3), Some(1700), "the forming bar's slot");
    assert_eq!(s.slot_open_time(4), None, "no such slot");

    assert_eq!(s.slot_at_time(1300), Some(1), "exactly on an open");
    assert_eq!(s.slot_at_time(1400), Some(1), "inside a bar");
    assert_eq!(s.slot_at_time(9_999), Some(3), "past the end: the newest");
    assert_eq!(s.slot_at_time(0), Some(0), "before the start: the oldest");
}

#[test]
fn an_empty_series_has_no_slot_to_point_at() {
    let s = ChartState::new(TICK.of(2));
    assert_eq!(s.slot_at_time(1_000), None);
    assert_eq!(s.slot_open_time(0), None);
}

/// The rebuild is what makes the lookup necessary: the same market time
/// lands on a different index once the bars are re-cut.
#[test]
fn the_slot_of_a_time_moves_when_the_spec_changes() {
    let mut s = ChartState::new(TICK.of(1));
    let trades: Vec<Trade> = (1..=8).map(trade).collect();
    s.ingest_backfill(&trades);
    let slot = s.slot_at_time(1500).expect("a slot for trade 5");
    assert_eq!(slot, 4, "tick(1): one bar per trade");

    s.set_spec(TICK.of(4));
    assert_eq!(s.slot_at_time(1500), Some(1), "tick(4): the second bar");
}

#[test]
fn setting_the_same_spec_is_a_noop() {
    let mut s = ChartState::new(TICK.of(2));
    s.ingest_backfill(&[trade(1), trade(2)]);
    let before = s.bars().len();
    s.set_spec(TICK.of(2));
    assert_eq!(s.bars().len(), before);
}

/// The first live print after a backfill must not copy the backfill.
///
/// Filled exactly, a contiguous tape made the next push reallocate the
/// whole loaded session on the UI thread — about 95 MB for a recovered
/// 1.7 M-print day, one dropped frame the moment the chart went live. The
/// chunked tape never moves a print it holds, so that push copies
/// nothing, and it holds at most one chunk it does not use.
#[test]
fn the_first_live_print_after_a_backfill_copies_nothing() {
    let history: Vec<Trade> = (5_001..=15_000).map(trade).collect();
    let older: Vec<Trade> = (1..=5_000).map(trade).collect();
    let mut s = ChartState::new(TICK.of(50));
    let first_live = |s: &mut ChartState, id: u64| {
        let before = crate::work_meter::tally();
        s.ingest_live(&trade(id));
        let copied = crate::work_meter::tally().since(before).realloc_copy_bytes;
        let tape_bytes = (s.trades.len() * std::mem::size_of::<Trade>()) as u64;
        assert!(
            copied < tape_bytes / 2,
            "the first live print copied {copied} bytes of a {tape_bytes}-byte tape"
        );
        assert!(
            s.trades.capacity() - s.trades.len() < quantick_engine::trade_tape::CHUNK_TRADES,
            "no more than one chunk is held unused"
        );
    };
    s.ingest_backfill(&history);
    first_live(&mut s, 15_001);
    // Paging older history in joins a new tape: chunked the same way.
    s.prepend_history(&older);
    first_live(&mut s, 15_002);
}
