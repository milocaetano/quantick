use super::*;

fn dec(v: i64) -> Decimal {
    Decimal::from(v)
}

/// A bar with no shadow beyond its body: open, close, and nothing else.
fn body(open: i64, close: i64) -> Bar {
    wicked(open, close, open.max(close), open.min(close))
}

/// A bar whose shadows reach past its body — the case the whole rule
/// exists for.
fn wicked(open: i64, close: i64, high: i64, low: i64) -> Bar {
    Bar {
        open_time: 0,
        close_time: 0,
        open: dec(open),
        high: dec(high),
        low: dec(low),
        close: dec(close),
        buy_volume: Decimal::ONE,
        sell_volume: Decimal::ONE,
        trade_count: 2,
    }
}

/// The trader's rule, walked on a sell zone: crossing is open-to-close,
/// and a body that never crossed the edge is not a cut however far
/// beyond it the bar finished.
#[test]
fn a_sell_only_cuts_the_low_when_the_body_crossed_it() {
    let region = Region::new(dec(100), dec(110));
    // Closed inside — the open is irrelevant, from above or below.
    assert_eq!(
        region.body_cut(Side::Sell, &body(115, 105)),
        BodyCut::ClosedInside
    );
    assert_eq!(
        region.body_cut(Side::Sell, &body(95, 105)),
        BodyCut::ClosedInside
    );
    // Opened above the low (over the band or inside it) and closed
    // below: the body cut the lower edge.
    assert_eq!(
        region.body_cut(Side::Sell, &body(115, 95)),
        BodyCut::CutThrough { edge: dec(100) }
    );
    assert_eq!(
        region.body_cut(Side::Sell, &body(105, 95)),
        BodyCut::CutThrough { edge: dec(100) }
    );
    // The whole body below the low: nothing was cut. This is the bug
    // that put a resting limit under a bar that never touched the band.
    assert_eq!(region.body_cut(Side::Sell, &body(99, 95)), BodyCut::NoCut);
    // Closed above the band: the far side, nothing to sell into.
    assert_eq!(
        region.body_cut(Side::Sell, &body(105, 115)),
        BodyCut::ClosedAway
    );
    assert_eq!(
        region.body_cut(Side::Sell, &body(120, 115)),
        BodyCut::ClosedAway
    );
}

/// A buy zone is the same rule mirrored around the high.
#[test]
fn a_buy_only_cuts_the_high_when_the_body_crossed_it() {
    let region = Region::new(dec(100), dec(110));
    assert_eq!(
        region.body_cut(Side::Buy, &body(95, 105)),
        BodyCut::ClosedInside
    );
    assert_eq!(
        region.body_cut(Side::Buy, &body(115, 105)),
        BodyCut::ClosedInside
    );
    assert_eq!(
        region.body_cut(Side::Buy, &body(95, 115)),
        BodyCut::CutThrough { edge: dec(110) }
    );
    assert_eq!(
        region.body_cut(Side::Buy, &body(105, 115)),
        BodyCut::CutThrough { edge: dec(110) }
    );
    assert_eq!(region.body_cut(Side::Buy, &body(111, 115)), BodyCut::NoCut);
    assert_eq!(
        region.body_cut(Side::Buy, &body(105, 95)),
        BodyCut::ClosedAway
    );
    assert_eq!(
        region.body_cut(Side::Buy, &body(90, 95)),
        BodyCut::ClosedAway
    );
}

/// The sentence the whole rule was written for: a shadow reaching deep
/// into the band is the level being probed and refused, not cut. The
/// verdict must not move when only the wicks do.
#[test]
fn wicks_never_change_the_verdict() {
    let region = Region::new(dec(100), dec(110));
    // Sell: body wholly under the band, upper shadow well inside it.
    assert_eq!(
        region.body_cut(Side::Sell, &wicked(99, 95, 108, 94)),
        BodyCut::NoCut
    );
    // The same body with no shadow at all answers the same.
    assert_eq!(region.body_cut(Side::Sell, &body(99, 95)), BodyCut::NoCut);
    // Buy: body wholly above the band, lower shadow inside it.
    assert_eq!(
        region.body_cut(Side::Buy, &wicked(111, 115, 116, 102)),
        BodyCut::NoCut
    );
    // And a genuine cut keeps its edge however far the shadows run.
    assert_eq!(
        region.body_cut(Side::Sell, &wicked(105, 95, 130, 70)),
        BodyCut::CutThrough { edge: dec(100) }
    );
}

/// The drawn edge belongs to the region on both tests, exactly as
/// [`Region::contains`] reads it: an open resting on the line opened
/// inside the band the human drew, so the bar that leaves it cuts.
#[test]
fn the_drawn_edge_counts_as_inside_for_the_open_too() {
    let region = Region::new(dec(100), dec(110));
    assert_eq!(
        region.body_cut(Side::Sell, &body(100, 95)),
        BodyCut::CutThrough { edge: dec(100) }
    );
    assert_eq!(
        region.body_cut(Side::Buy, &body(110, 115)),
        BodyCut::CutThrough { edge: dec(110) }
    );
    // A close on the line is inside, so it is a market entry, not a cut.
    assert_eq!(
        region.body_cut(Side::Sell, &body(115, 100)),
        BodyCut::ClosedInside
    );
}

#[test]
fn edges_are_inside_and_order_does_not_matter() {
    let drawn_down = Region::new(dec(110), dec(100));
    let drawn_up = Region::new(dec(100), dec(110));
    assert_eq!(drawn_down, drawn_up);
    assert!(drawn_up.contains(dec(100)));
    assert!(drawn_up.contains(dec(110)));
    assert!(drawn_up.contains(dec(105)));
    assert!(!drawn_up.contains(dec(99)));
    assert!(!drawn_up.contains(dec(111)));
}
