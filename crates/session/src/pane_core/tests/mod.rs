//! The pane core's tests: the series, the history recut, the indicator
//! worker's traffic and the marks anchored to the bars, driven through a
//! pane on the test host's threads.

pub(crate) use super::test_support::ChartPane;
use super::*;
use quantick_chart::indicator_session::MAX_LANE_RUNGS;
use quantick_chart::state::BarSpec;
use quantick_chart::viewport::Viewport;
use quantick_drawings::gesture::SharedEdit;
use quantick_drawings::{self as drawings, ChartPoint, DrawingScope};
use rust_decimal::Decimal;

mod alert_observation_tests;
mod flow_history_tests;
mod lane_transport_tests;
mod layer_reads_tests;
mod price_side_tests;
mod renko_tests;

/// The fixture tape's first print.
const TAPE_START_MS: i64 = 1_700_000_000_000;

/// One print of that tape: a second apart, flat at a hundred.
fn print_at(index: u64) -> quantick_engine::Trade {
    use rust_decimal::Decimal;
    quantick_engine::Trade {
        agg_id: index,
        timestamp_ms: TAPE_START_MS + index as i64 * 1_000,
        price: Decimal::from(100),
        quantity: Decimal::ONE,
        side: quantick_engine::Side::Buy,
    }
}

/// A pane holding `count` of those prints, `per_bar` of them to a bar.
pub(crate) fn pane_of_prints(count: u64, per_bar: u64) -> ChartPane {
    let mut pane = ChartPane::flow(1, BarSpec::Tick(per_bar), "TESTUSDT".to_owned());
    let trades: Vec<_> = (0..count).map(print_at).collect();
    pane.ingest_backfill(&trades);
    pane
}

/// A mark placed on the bar at `slot`, shared with the tab's other panes.
pub(crate) fn shared_mark_at(pane: &mut ChartPane, slot: usize, price: f64) {
    let time = pane.slot_open_time(slot).expect("the slot holds a bar");
    #[allow(clippy::cast_precision_loss)]
    let point = ChartPoint::at_time(slot as f32 + 0.5, price, Some(time));
    pane.drawings.place(
        drawings::DRAWING_TOOLS
            .into_iter()
            .find(|tool| tool.id() == "horizontal-line")
            .expect("the horizontal line is registered"),
        point,
    );
    pane.drawings
        .selected_mut()
        .expect("placement selects what it completed")
        .scope = DrawingScope::AllCharts;
}

/// The pane hands an edit from another pane to its marks through its own
/// series: where that lands is `quantick-drawings`' `shared_tests`; this is
/// the one path test.
#[test]
fn an_edit_from_the_other_pane_lands_on_this_panes_own_bars() {
    let mut pane = pane_of_prints(20, 1);
    shared_mark_at(&mut pane, 4, 100.0);

    // The other chart reports where it put the handle in market time; this
    // pane is the one that knows which of *its* bars that is.
    let moved_to = pane.slot_open_time(11).expect("the slot holds a bar");
    pane.shared_marks_mut().apply_edit(SharedEdit::MoveAnchor {
        index: 0,
        anchor: 0,
        time_ms: moved_to,
        price: 101.5,
        time_projected: false,
    });

    let point = pane.drawings.items()[0].points[0];
    assert_eq!(point.time_ms, Some(moved_to));
    assert_eq!(slot_of(point.bar), 11, "resolved into this pane");
    assert!((point.price - 101.5).abs() < f64::EPSILON);
}

/// A drawing gesture's frame borrows the pane's store, mutably, beside a
/// projection that reads this pane's own bars and zoom.
#[test]
fn drawing_gestures_lend_the_store_beside_the_panes_own_projection() {
    let mut pane = pane_of_prints(20, 1);
    let time = pane.slot_open_time(7).expect("the slot holds a bar");
    let px_per_bar = pane.model.viewport.px_per_bar();

    let (_gestures, drawings, projection) = pane.drawing_gestures();
    assert_eq!(projection.series.covering_slot_at_time(time), Some(7));
    assert!((projection.viewport.px_per_bar() - px_per_bar).abs() < f32::EPSILON);
    drawings.place(
        drawings::DRAWING_TOOLS
            .into_iter()
            .find(|tool| tool.id() == "horizontal-line")
            .expect("the horizontal line is registered"),
        ChartPoint::at_time(7.5, 100.0, Some(time)),
    );

    assert_eq!(
        pane.drawings.items().len(),
        1,
        "placed in this pane's store"
    );
}

/// The trader's report: after a timeframe switch a rectangle stayed as
/// faded borders. A mark placed at print 5 on a tape that starts at print
/// 10 is off the series; older bars arriving must put it back on its bar,
/// whether they come as trades or as a venue prefix.
#[test]
fn older_history_puts_an_off_series_mark_back_on_its_bar() {
    for as_prefix in [false, true] {
        let mut pane = ChartPane::flow(1, BarSpec::Tick(1), "TESTUSDT".to_owned());
        pane.ingest_backfill(&(10..20).map(print_at).collect::<Vec<_>>());
        let line = drawings::DRAWING_TOOLS
            .into_iter()
            .find(|tool| tool.id() == "horizontal-line")
            .expect("the horizontal line is registered");
        pane.drawings.place(
            line,
            ChartPoint::at_time(5.5, 100.0, Some(TAPE_START_MS + 5_000)),
        );
        pane.reanchor_drawings(pane.slots());
        assert!(pane.drawings.items()[0].off_series, "the tape misses it");

        if as_prefix {
            let older = pane_of_prints(10, 1).series_read().closed_bars();
            assert!(pane.install_history_prefix(older));
        } else {
            pane.prepend_history(&(0..10).map(print_at).collect::<Vec<_>>());
        }

        let drawing = &pane.drawings.items()[0];
        assert!(!drawing.off_series, "reached (prefix: {as_prefix})");
        assert_eq!(slot_of(drawing.points[0].bar), 5, "prefix: {as_prefix}");
    }
}

/// A recut from ticks to time keeps the view's right edge on the bar that
/// holds the market time it showed, and the marks on their market time.
#[test]
fn a_recut_keeps_the_right_edge_time_and_the_marks() {
    let mut pane = pane_of_prints(60, 1);
    shared_mark_at(&mut pane, 30, 100.0);
    let mark_ms = pane.slot_open_time(30);
    let (px, slots) = (pane.model.viewport.px_per_bar(), pane.slots());
    pane.model.viewport.pan_pixels(20.0 * px, slots);
    let edge_ms = pane.right_edge_time().expect("scrolled off the live edge");

    let mark = pane.begin_recut(|pane| pane.set_spec(BarSpec::Time(10_000)));
    pane.finish_recut(mark);

    let edge_bar = pane.slot_at_time(edge_ms).expect("the edge is on the tape");
    assert_eq!(pane.right_edge_time(), pane.slot_open_time(edge_bar));
    let point = pane.drawings.items()[0].points[0];
    assert_eq!(point.time_ms, mark_ms, "the mark keeps its market time");
    assert_eq!(
        slot_of(point.bar),
        3,
        "thirty seconds in, on ten-second bars"
    );
}

/// The slot a stored fractional anchor sits on, asked of the one owner.
///
/// A test that recomputes it — `bar.floor()`, as five of these did — is a
/// second copy of the projection rule, free to disagree with the
/// production one and to keep passing while it does. See
/// [`Viewport::slot_of`], whose whole doc is about two producers that
/// write these coordinates differently.
fn slot_of(bar: f32) -> usize {
    Viewport::slot_of(bar).expect("a placed anchor sits on a slot")
}

/// The rung budget is the lane's width in pixels, not a constant: a lane
/// narrow enough to be a sliver is not worth sixty evaluations, and a
/// chart with no lane at all is worth none.
#[test]
fn the_rung_budget_follows_the_lane_and_is_zero_without_one() {
    assert_eq!(lane_rungs(0.0), 0, "no lane, no ladder");
    assert_eq!(lane_rungs(-5.0), 0);
    assert_eq!(lane_rungs(f32::NAN), 0);

    assert_eq!(lane_rungs(60.0), 10);
    assert_eq!(
        lane_rungs(1.0),
        1,
        "a sliver of a lane still gets its live edge"
    );
    assert_eq!(
        lane_rungs(100_000.0),
        MAX_LANE_RUNGS,
        "the ceiling is a cost statement and holds at any width"
    );
}

/// A plain reset is a new market: the counter readings go with the series.
/// The keeping reset is the same market restarting — a reload, a seek — and
/// the readings stay for the prints about to be replayed.
#[test]
fn a_reset_drops_the_readings_unless_the_market_is_the_same() {
    let reading = quantick_engine::DealSample {
        time_ms: 1_000,
        session_deals: 5_000_400,
    };
    let mut pane = pane_of_prints(4, 2);
    pane.series.state.observe_deals(reading);
    pane.reset_series_with(true);
    assert_eq!(
        pane.series.state.deal_samples(),
        &[reading],
        "the same market keeps them"
    );
    assert!(
        pane.series.state.bars().is_empty(),
        "the series itself is gone"
    );
    pane.reset_series();
    assert!(
        pane.series.state.deal_samples().is_empty(),
        "a new market starts clean"
    );
}

fn finish_prefix_indicators(pane: &mut ChartPane) {
    let (tx, rx) = std::sync::mpsc::channel();
    pane.indicator_worker
        .send(quantick_chart::indicator_session::WorkerCommand::Flush(tx));
    assert_eq!(pane.indicator_worker.await_reply(&rx), Some(()));
    pane.apply_indicator_events();
}

#[test]
fn venue_prefix_shifts_the_pane_view_as_before() {
    let mut pane = ChartPane::flow(1, BarSpec::Tick(1), "TESTUSDT".to_owned());
    pane.ingest_backfill(&(10..20).map(print_at).collect::<Vec<_>>());
    shared_mark_at(&mut pane, 4, 100.0);
    pane.model.viewport.pan_pixels(20.0, pane.slots());
    pane.add_indicator(quantick_chart::indicator_session::IndicatorSource::Script {
        name: "close.js".to_owned(),
        text: quantick_indicators::javascript::fake::closes("Close", 1),
    });
    finish_prefix_indicators(&mut pane);
    let edge = pane.model.viewport.right_edge_bar(pane.slots());
    let point = pane.drawings.items()[0].points[0];
    let mut prefix = pane_of_prints(4, 1).series_read().closed_bars();
    for (index, bar) in prefix.iter_mut().enumerate() {
        let price = Decimal::from(101 + index as u64);
        bar.open = price;
        bar.high = price;
        bar.low = price;
        bar.close = price;
    }
    // Growth, unchanged, equal-length replacement, shrink, then lead-only.
    for (bars, lead, changed, count) in [
        (prefix.clone(), None, true, 4),
        (prefix.clone(), None, false, 4),
        (
            prefix[1..]
                .iter()
                .cloned()
                .chain(prefix.last().cloned())
                .collect(),
            None,
            true,
            4,
        ),
        (prefix[..2].to_vec(), None, true, 2),
        (prefix[..2].to_vec(), Some(prefix[0].clone()), true, 2),
    ] {
        let old_count = pane.series.history_prefix.len();
        let old_column = pane.indicators.all()[0].columns[0].clone();
        assert_eq!(pane.install_venue_history(bars, lead, false, None), changed);
        let aligned = &pane.indicators.all()[0].columns[0];
        let added = (count as usize).saturating_sub(old_count);
        assert_eq!(aligned.len(), old_column.len() + added);
        assert!(aligned[..added].iter().all(|value| value.is_nan()));
        assert_eq!(&aligned[added..], old_column.as_slice());
        assert_eq!(
            pane.model.viewport.right_edge_bar(pane.slots()),
            edge + count as f32
        );
        let shifted = pane.drawings.items()[0].points[0];
        assert_eq!(shifted.bar, point.bar + count as f32);
        assert_eq!(shifted.time_ms, point.time_ms);
        finish_prefix_indicators(&mut pane);
        let expected: Vec<_> = pane
            .series_read()
            .closed_bars()
            .iter()
            .map(|bar| {
                use rust_decimal::prelude::ToPrimitive;
                bar.close.to_f64().unwrap()
            })
            .collect();
        assert_eq!(pane.indicators.all()[0].rows, expected.len());
        assert_eq!(pane.indicators.all()[0].columns[0], expected);
    }
}

#[test]
fn prefix_install_rejects_history_from_before_reset_or_recut() {
    for reset in [true, false] {
        let mut pane = ChartPane::flow(1, BarSpec::Tick(1), "TESTUSDT".to_owned());
        pane.ingest_backfill(&(10..20).map(print_at).collect::<Vec<_>>());
        pane.install_history_prefix(pane_of_prints(2, 1).series_read().closed_bars());
        pane.receive_history(std::sync::Arc::new((2..10).map(print_at).collect()), true);
        // Produce a candidate but leave it unpublished across the change.
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        while !pane.prepare_history() {
            assert!(std::time::Instant::now() < deadline);
            std::thread::yield_now();
        }
        if reset {
            pane.reset_series();
            pane.ingest_backfill(&(30..34).map(print_at).collect::<Vec<_>>());
            assert!(pane.prepare_history());
            assert!(!pane.install_history());
            assert_eq!(pane.series.state.trades().len(), 4);
            assert_eq!(pane.slot_open_time(0), Some(TAPE_START_MS + 30_000));
            assert!(pane.series.history_prefix.is_empty());
        } else {
            pane.set_spec(BarSpec::Tick(2));
            assert!(
                !pane.prepare_history(),
                "the old candidate must be rejected"
            );
            assert!(!pane.install_history());
            while !pane.prepare_history() {
                assert!(std::time::Instant::now() < deadline);
                std::thread::yield_now();
            }
            assert!(pane.install_history());
            assert_eq!(pane.series.state.spec(), &BarSpec::Tick(2));
            assert_eq!(pane.series.state.trades().len(), 18);
            assert_eq!(pane.series.state.bars().len(), 9);
        }
    }
}

#[test]
fn prefix_install_preserves_live_and_replay_results() {
    let trades: Vec<_> = (10..20).map(print_at).collect();
    let mut live = ChartPane::flow(1, BarSpec::Tick(1), "TESTUSDT".to_owned());
    let mut replay = ChartPane::flow(2, BarSpec::Tick(1), "TESTUSDT".to_owned());
    for trade in &trades {
        live.ingest_live_trade(trade);
    }
    // Replay seek restores recorded history before subsequent streamed prints.
    replay.ingest_backfill(&trades[..5]);
    for trade in &trades[5..] {
        replay.ingest_live_trade(trade);
    }
    let baseline = live.series_read().closed_bars();
    for pane in [&mut live, &mut replay] {
        shared_mark_at(pane, 4, 100.0);
        pane.model.viewport.pan_pixels(20.0, pane.slots());
        let edge = pane.model.viewport.right_edge_bar(pane.slots());
        let point = pane.drawings.items()[0].points[0];
        let prefix = pane_of_prints(4, 1).series_read().closed_bars();
        assert!(pane.install_history_prefix(prefix.clone()));
        assert_eq!(&pane.series_read().closed_bars()[4..], baseline.as_slice());
        assert_eq!(pane.model.viewport.right_edge_bar(pane.slots()), edge + 4.0);
        assert_eq!(pane.drawings.items()[0].points[0].bar, point.bar + 4.0);
        assert_eq!(pane.drawings.items()[0].points[0].time_ms, point.time_ms);
        assert!(!pane.install_history_prefix(prefix));
        assert!(pane.install_history_prefix(Vec::new()));
        assert_eq!(pane.series_read().closed_bars(), baseline);
        assert_eq!(pane.model.viewport.right_edge_bar(pane.slots()), edge);
        assert_eq!(pane.drawings.items()[0].points[0], point);
    }
    assert_eq!(
        live.series_read().closed_bars(),
        replay.series_read().closed_bars()
    );
}

/// A note is spaced at this pane's zoom and, on a band with a scale, that
/// band's value axis; with no mark, no scale or no band the value axis is
/// left unknown.
#[test]
fn a_note_spacing_reads_the_pane_zoom_and_its_band_scale() {
    use quantick_chart::geometry::PriceScale;
    use quantick_drawings::gesture::Band;
    use quantick_drawings::{DrawingBand, Px, PxRect, TextSpacing, pos2};

    let mut pane = ChartPane::time(1, 60_000);
    pane.model.viewport.set_px_per_bar(12.0);
    let px_per_bar = pane.model.viewport.px_per_bar();
    let line = DrawingTool::by_id("horizontal-line").expect("registered tool");
    assert!(
        pane.drawings
            .place(line, ChartPoint::at_time(3.0, 100.0, None))
    );
    let mark = &pane.drawings.items()[0];
    let scale = PriceScale::from_range(0.0, 100.0, 0.0, 200.0);
    let price = |scale| Band {
        key: DrawingBand::Price,
        rect: PxRect::from_min_max(Px::default(), pos2(400.0, 200.0)),
        scale,
        label: "price".into(),
        refusal: None,
    };
    let time_only = TextSpacing::horizontal(px_per_bar);
    let rows = [
        ("no mark", vec![price(Some(scale))], None, time_only),
        (
            "a mark on a scaled band",
            vec![price(Some(scale))],
            Some(mark),
            TextSpacing::at(px_per_bar, Some(&scale)),
        ),
        (
            "a band with no scale",
            vec![price(None)],
            Some(mark),
            time_only,
        ),
        ("a mark on no band", Vec::new(), Some(mark), time_only),
    ];
    for (row, bands, on, spacing) in rows {
        assert_eq!(pane.text_spacing(&bands, on), spacing, "{row}");
    }
}

/// A chart-window cursor survives a live append and not a rewrite: the
/// pagination revision stays on an append and moves on a prepend.
#[test]
fn a_live_append_keeps_the_pagination_revision_and_a_prepend_moves_it() {
    let mut pane = ChartPane::flow(1, BarSpec::Tick(1), "TESTUSDT".to_owned());
    pane.ingest_backfill(&(5..10).map(print_at).collect::<Vec<_>>());
    let before = pane.pagination_revision();
    pane.ingest_live_trade(&print_at(10));
    assert_eq!(pane.pagination_revision(), before, "appended");
    pane.prepend_history(&(0..5).map(print_at).collect::<Vec<_>>());
    assert_ne!(pane.pagination_revision(), before, "rewritten");
}
