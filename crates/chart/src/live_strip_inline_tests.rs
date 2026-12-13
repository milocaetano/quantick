use super::*;
use quantick_engine::Side;
use std::str::FromStr as _;

fn dec(value: &str) -> Decimal {
    Decimal::from_str(value).unwrap()
}

/// A minimal cluster: only the fields the histogram reads carry data.
fn cluster(side: Side, bucket: &str, quantity: &str, last_ms: i64) -> AggressionPrimitive {
    AggressionPrimitive {
        agg_id: 1,
        agg_ids: vec![1],
        generation: None,
        side,
        consumed_side: match side {
            Side::Buy => quantick_orderbook::BookSide::Ask,
            Side::Sell => quantick_orderbook::BookSide::Bid,
        },
        quantity: dec(quantity),
        buy_share: match side {
            Side::Buy => 1.0,
            Side::Sell => 0.0,
        },
        live: false,
        price_bucket: dec(bucket),
        price: dec(bucket),
        price_span: Decimal::ONE,
        trade_count: 1,
        first_timestamp_ms: last_ms,
        last_timestamp_ms: last_ms,
        timestamp_quantity: Decimal::from(last_ms) * dec(quantity),
        matched_quantity: Decimal::ZERO,
        buy_quantity: match side {
            Side::Buy => dec(quantity),
            Side::Sell => Decimal::ZERO,
        },
        matched_fraction: 0.0,
        liquidity_event_ids: Vec::new(),
        x: 0.5,
        y: 0.5,
        size: 0.5,
        folded_marks: 0,
    }
}

/// The strip reads the forming bar from the candles' marks even when the
/// candles are hidden, so a tape alone on the pane may not fold those marks
/// down to the two a pane always keeps.
#[test]
fn a_tape_alone_keeps_every_row_of_the_forming_bar() {
    use quantick_engine::{Bar, Trade};
    use quantick_orderflow::config::{DisplayGrouping, HeatmapConfig, LiveLaneStyle};
    use quantick_orderflow::history::LiquidityHistory;
    use quantick_orderflow::projection::{PriceWindow, project_live, project_settled};
    use quantick_orderflow::{BarTimeline, LiveEdge};

    const OPEN_MS: i64 = 15_000;
    const PRICES: u32 = 20;
    let bar = |open_time, close_time| Bar {
        open_time,
        close_time,
        open: dec("100"),
        high: dec("120"),
        low: dec("100"),
        close: dec("100"),
        buy_volume: Decimal::ONE,
        sell_volume: Decimal::ONE,
        trade_count: 2,
    };
    let mut history = LiquidityHistory::new(HeatmapConfig {
        enabled: false,
        show_aggressions: true,
        price_grouping: Decimal::ONE,
        display_grouping: DisplayGrouping::Native,
        bubble_cluster_ms: 0,
        bubble_dust_merge_ms: 0,
        bubble_candle_summary: true,
        max_aggression_primitives: 100,
        live_lane: LiveLaneStyle {
            enabled: true,
            tape_only: true,
            ..LiveLaneStyle::default()
        },
        ..HeatmapConfig::default()
    });
    for row in 0..PRICES {
        history.record_aggression(&Trade {
            agg_id: u64::from(row) + 1,
            timestamp_ms: OPEN_MS + 100 + i64::from(row),
            price: Decimal::from(100 + row),
            quantity: Decimal::ONE,
            side: Side::Buy,
        });
    }
    let closed = [bar(0, 5_000), bar(5_000, 10_000), bar(10_000, OPEN_MS)];
    let timeline = BarTimeline::from_bars(
        0,
        &closed,
        Some(&bar(OPEN_MS, 20_000)),
        Some(LiveEdge {
            now_ms: 20_000,
            window_ms: 5_000,
            reference_ms: 5_000,
            on_newest_bar: true,
        }),
    );
    let prices = PriceWindow::new(dec("95"), dec("125")).unwrap();
    let settled = project_settled(&history, &timeline, prices, None);
    let live = project_live(&history, &timeline, prices, &settled, None);
    let frame = settled.with_live(live, history.config());

    let rows = forming_rows(Some(&frame), Decimal::ONE, Some(OPEN_MS), None);
    assert_eq!(rows.len(), PRICES as usize, "{rows:?}");
    assert_eq!(frame.folded_aggressions, 0, "nothing to fold under budget");
}

#[test]
fn the_histogram_keeps_only_the_forming_bar_and_sums_per_bucket() {
    let clusters = vec![
        // Closed-bar cluster: ended before the forming bar opened.
        cluster(Side::Buy, "100", "50", 900),
        // Forming bar: two buys in one bucket, one sell in another.
        cluster(Side::Buy, "100", "2", 1_100),
        cluster(Side::Buy, "100", "3", 1_200),
        cluster(Side::Sell, "99", "4", 1_150),
    ];
    let rows = aggression_rows(&clusters, 1_000, false, Decimal::ONE);
    assert_eq!(
        rows,
        vec![
            HistogramRow {
                price_bucket: dec("99"),
                price_span: Decimal::ONE,
                buy: Decimal::ZERO,
                sell: dec("4"),
            },
            HistogramRow {
                price_bucket: dec("100"),
                price_span: Decimal::ONE,
                buy: dec("5"),
                sell: Decimal::ZERO,
            },
        ]
    );
    // The bar's heaviest single-side bucket sets full width.
    assert_eq!(histogram_reference(&rows), dec("5"));
    assert_eq!(histogram_reference(&[]), Decimal::ZERO);
}
/// A summarized frame carries the forming bar's prints twice on purpose —
/// once on the tape, once inside the bar's pie — so the strip reads the
/// pies alone. Summing both counted the same contract twice and quietly
/// lengthened exactly the rows a trader is watching.
#[test]
fn a_summarized_frame_is_not_counted_twice() {
    let mut pie = cluster(Side::Buy, "100", "10", 1_500);
    pie.live = false;
    pie.buy_share = 0.6;
    pie.buy_quantity = dec("6");
    let mut tape = cluster(Side::Buy, "100", "6", 1_500);
    tape.live = true;

    let summarized = aggression_rows(&[pie.clone(), tape.clone()], 1_000, true, Decimal::ONE);
    assert_eq!(summarized.len(), 1);
    assert_eq!(
        summarized[0].buy + summarized[0].sell,
        dec("10"),
        "the pie already holds the tape's prints"
    );
    assert_eq!(
        (summarized[0].buy, summarized[0].sell),
        (dec("6"), dec("4")),
        "a two-sided mark is split by its buy share, not dumped on one column"
    );

    // Without the summary the two panes are disjoint, so both are read.
    let raw = aggression_rows(&[pie, tape], 1_000, false, Decimal::ONE);
    assert_eq!(raw[0].buy + raw[0].sell, dec("16"));
}

/// The tape clusters at capture resolution and the candles at the display
/// grouping, so one price arrives as two keys. The strip snaps both to the
/// frame's own row height or it draws two rows for one price, each sized
/// against a width that matches neither.
#[test]
fn marks_from_both_panes_land_in_one_row() {
    let mut fine = cluster(Side::Buy, "100.03", "2", 1_500);
    fine.live = true;
    let mut coarse = cluster(Side::Buy, "100.00", "3", 1_500);
    coarse.live = false;
    let rows = aggression_rows(&[fine, coarse], 1_000, false, dec("0.04"));
    assert_eq!(rows.len(), 1, "one price, one row");
    assert_eq!(rows[0].price_bucket, dec("100.00"));
    assert_eq!(rows[0].buy, dec("5"));
}

/// A pie is split by its exact bought quantity, never by the `f32` share,
/// which cannot hold a third of a contract.
#[test]
fn a_pie_splits_by_its_exact_buy_quantity() {
    let mut pie = cluster(Side::Sell, "100", "3", 1_500);
    pie.buy_quantity = Decimal::ONE;
    pie.buy_share = 0.333_333_34;
    let rows = aggression_rows(&[pie], 1_000, false, Decimal::ONE);
    assert_eq!((rows[0].buy, rows[0].sell), (Decimal::ONE, dec("2")));
}

/// A volume dot many ticks tall is filed across its level, the way a
/// regional fold is: one row spanning the level, never the whole quantity
/// in the row of its weighted price, where nothing may have traded.
#[test]
fn a_volume_dot_is_filed_across_its_level() {
    let mut dot = cluster(Side::Buy, "100", "4", 1_500);
    dot.price_span = dec("5");
    dot.price = dec("102");
    let rows = aggression_rows(&[dot], 1_000, false, Decimal::ONE);
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].price_bucket, dec("100"));
    assert_eq!(rows[0].price_span, dec("5"), "the whole level");
    assert_eq!(rows[0].buy, dec("4"));
}

/// A footprint's levels become rows on the frame's grouping: two
/// one-tick levels inside one row sum, each side apart.
#[test]
fn a_footprint_is_summed_into_the_frames_rows() {
    let mut ladder = quantick_engine::FootprintBuilder::new(Decimal::ONE, 100);
    for (agg_id, price, quantity, side) in [
        (1, "100", "2", Side::Buy),
        (2, "101", "3", Side::Sell),
        (3, "102", "1", Side::Buy),
    ] {
        ladder.push(&quantick_engine::Trade {
            agg_id,
            timestamp_ms: 1_000,
            price: dec(price),
            quantity: dec(quantity),
            side,
        });
    }
    let rows = footprint_rows(ladder.partial().expect("a ladder"), dec("2"));
    let read: Vec<_> = rows
        .iter()
        .map(|row| (row.price_bucket, row.price_span, row.buy, row.sell))
        .collect();
    assert_eq!(
        read,
        vec![
            (dec("100"), dec("2"), dec("2"), dec("3")),
            (dec("102"), dec("2"), dec("1"), Decimal::ZERO),
        ]
    );
}
