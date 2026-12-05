use super::*;

#[test]
fn the_synthetic_prefix_is_a_fixed_function_of_its_inputs() {
    let bars = synthetic_prefix(600_000, Decimal::from(100), 3);
    let shape: Vec<_> = bars
        .iter()
        .map(|bar| {
            (
                bar.open_time,
                bar.close_time,
                bar.open,
                bar.high,
                bar.low,
                bar.close,
            )
        })
        .collect();
    let d = Decimal::from;
    assert_eq!(
        shape,
        [
            (420_000, 479_999, d(101), d(103), d(99), d(100)),
            (480_000, 539_999, d(102), d(104), d(100), d(102)),
            (540_000, 599_999, d(103), d(105), d(101), d(104)),
        ]
    );
    for bar in &bars {
        assert_eq!(
            (bar.buy_volume, bar.sell_volume, bar.trade_count),
            (d(2), d(3), 7)
        );
    }
    assert_eq!(
        bars.last().map(|bar| bar.close_time),
        Some(599_999),
        "the prefix closes 1 ms before the tape's first bar opens"
    );
    assert!(synthetic_prefix(600_000, d(100), 0).is_empty());
}

#[test]
fn the_venue_history_scene_waits_for_a_seam_and_picks_its_slice() {
    for (demo, bars, staged) in [
        (VenueHistoryDemo::Complete, 0, None),
        (VenueHistoryDemo::Partial, DEMO_PREFIX_MIN_BARS - 1, None),
        (
            VenueHistoryDemo::Complete,
            DEMO_PREFIX_MIN_BARS,
            Some((DEMO_PREFIX_CANDLES, OhlcvSlice::Last { complete: true })),
        ),
        (
            VenueHistoryDemo::Partial,
            DEMO_PREFIX_MIN_BARS,
            Some((DEMO_PREFIX_CANDLES, OhlcvSlice::More)),
        ),
    ] {
        assert_eq!(demo.stage(bars), staged, "{demo:?} at {bars} bars");
    }
}
