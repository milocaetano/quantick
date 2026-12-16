//! A frame merges its two halves' marks in the order one stable sort of
//! both, the settled half first, gives: by time, and for dots by quantity
//! first. The settled half is ordered once when built; a frame only sorts
//! its live marks.

use super::*;

fn mark(step: u64, live: bool) -> AggressionPrimitive {
    // Deterministic collisions in quantity, time and range, so ties and the
    // settled-first rule are both exercised.
    let first = i64::try_from(step * 7 % 13).unwrap() * 10;
    AggressionPrimitive {
        agg_id: step * 31 % 5,
        agg_ids: vec![step],
        generation: Some(1),
        side: Side::Buy,
        consumed_side: BookSide::Ask,
        quantity: Decimal::from(step * 11 % 4),
        buy_share: 1.0,
        live,
        price_bucket: Decimal::from(step % 3),
        price_span: Decimal::ONE,
        price: Decimal::from(step % 3),
        trade_count: 1,
        first_timestamp_ms: first,
        last_timestamp_ms: first + i64::try_from(step % 2).unwrap(),
        timestamp_quantity: Decimal::ZERO,
        matched_quantity: Decimal::ZERO,
        buy_quantity: Decimal::ZERO,
        matched_fraction: 0.0,
        liquidity_event_ids: Vec::new(),
        x: step as f64,
        y: 0.0,
        size: 0.0,
        folded_marks: 0,
    }
}

/// The order `with_live` gave before it merged: both halves concatenated,
/// sorted by time, then, for dots, stably by quantity.
fn reference(
    settled: &[AggressionPrimitive],
    live: &[AggressionPrimitive],
    dots: bool,
) -> Vec<AggressionPrimitive> {
    let mut all: Vec<_> = settled.iter().chain(live).cloned().collect();
    all.sort_by(|a, b| {
        a.first_timestamp_ms
            .cmp(&b.first_timestamp_ms)
            .then_with(|| a.last_timestamp_ms.cmp(&b.last_timestamp_ms))
            .then_with(|| a.live.cmp(&b.live))
            .then_with(|| a.price_bucket.cmp(&b.price_bucket))
            .then_with(|| a.agg_id.cmp(&b.agg_id))
    });
    if dots {
        all.sort_by_key(|mark| mark.quantity);
    }
    all
}

#[test]
fn a_frame_merges_its_halves_in_the_order_one_sort_gives() {
    let grouping =
        EffectiveGrouping::resolve(DisplayGrouping::default(), Decimal::ONE, Decimal::TEN);
    for dots in [false, true] {
        // Settled marks may share a whole key with each other (equal x is
        // the only difference), and live ones with live ones.
        let settled_marks: Vec<_> = (0..40).map(|step| mark(step, false)).collect();
        let live_marks: Vec<_> = (40..90).map(|step| mark(step, true)).collect();
        let mut settled = SettledProjection::empty(true, grouping);
        settled.volume_dots = dots;
        settled.aggressions = settled_marks.clone();
        model::order_marks(&mut settled.aggressions, dots);
        let frame = settled.with_live(
            LiveMarks {
                aggressions: live_marks.clone(),
                ..LiveMarks::default()
            },
            &HeatmapConfig::default(),
        );
        assert_eq!(
            frame.aggressions,
            reference(&settled_marks, &live_marks, dots),
            "dots: {dots}"
        );
    }
}
