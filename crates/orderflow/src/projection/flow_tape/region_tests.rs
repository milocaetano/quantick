use super::*;

/// Market time keys by the second whatever the candle; a zoom region by
/// whole candles whatever the time.
#[test]
fn a_region_is_keyed_in_market_data() {
    assert_eq!(FlowRegionSpan::Time.key(7, 2_999), 2);
    assert_eq!(FlowRegionSpan::Time.key(900, 2_999), 2);
    assert_eq!(FlowRegionSpan::Time.key(7, -1), -1);
    let four = FlowRegionSpan::Candles(4);
    assert_eq!(four.key(0, 5_000), 0);
    assert_eq!(four.key(3, 0), 0);
    assert_eq!(four.key(4, 0), 1);
    assert_eq!(four.key(11, 99_000), 2);
    assert_eq!(
        FlowRegionSpan::Candles(0).key(5, 0),
        5,
        "never a division by zero"
    );
    assert_eq!(FlowRegionSpan::default(), FlowRegionSpan::Time);
    assert_eq!(FlowRegionSpan::Time.candles(), None);
    assert_eq!(four.candles(), Some(4));
}

/// Zooming out widens the region one rung at a time; each rung is a whole
/// union of the one before.
#[test]
fn the_region_widens_as_the_candles_narrow() {
    let rung = |px| FlowRegionSpan::held(None, px);
    assert_eq!(rung(120.0), 1);
    assert_eq!(rung(48.0), 1);
    assert_eq!(rung(47.0), 2);
    assert_eq!(rung(17.0), 4);
    assert_eq!(rung(8.0), 8);
    assert_eq!(rung(2.0), 32);
    assert_eq!(
        rung(0.001),
        2_048,
        "the widest rung when none is wide enough"
    );
    for pair in FLOW_REGION_CANDLE_LADDER.windows(2) {
        assert_eq!(pair[1], pair[0] * 2);
    }
}

/// Inside the band a wobbling zoom keeps its rung, in both directions,
/// and an unmeasurable candle keeps whatever is held.
#[test]
fn a_held_rung_survives_a_wobble() {
    // Four candles at 12 px are exactly the least width.
    assert_eq!(FlowRegionSpan::held(Some(4), 12.0), 4);
    assert_eq!(FlowRegionSpan::held(Some(4), 11.9), 8, "too narrow: widen");
    // Still held while its half is under 60 px (candles under 30 px).
    assert_eq!(FlowRegionSpan::held(Some(4), 29.0), 4);
    assert_eq!(FlowRegionSpan::held(Some(4), 30.0), 2, "its half now fits");
    assert_eq!(FlowRegionSpan::held(Some(1), 500.0), 1);
    assert_eq!(FlowRegionSpan::held(Some(3), 20.0), 4, "off the ladder");
    for unmeasurable in [0.0, -1.0, f64::NAN, f64::INFINITY] {
        assert_eq!(FlowRegionSpan::held(Some(8), unmeasurable), 8);
    }
}
