//! A bubble already drawn keeps its size while later prints move the
//! session scale (#1869): the past is sized against the scale in force
//! when it began, never against what came after.

use super::*;

/// Sizes of the settled marks that began before `before_ms`, by id.
fn past_sizes(history: &LiquidityHistory, closed: &[Bar], before_ms: i64) -> Vec<(u64, f32)> {
    let last = closed.last().expect("a closed bar").close_time;
    let timeline = BarTimeline::from_bars(0, closed, None, live(last + 5_000, closed));
    let prices = PriceWindow::new(dec("60"), dec("140")).unwrap();
    let mut sizes: Vec<(u64, f32)> = project(history, &timeline, prices)
        .aggressions
        .iter()
        .filter(|mark| !mark.live && mark.first_timestamp_ms < before_ms)
        .map(|mark| (mark.agg_id, mark.size))
        .collect();
    sizes.sort_by_key(|(agg_id, _)| *agg_id);
    sizes
}

#[test]
fn later_prints_never_resize_a_drawn_bubble() {
    for (row, candle_summary, size_reference) in [
        ("pies, p99", true, BubbleSizeReference::VisibleP99),
        ("pies, max", true, BubbleSizeReference::VisibleMax),
        ("prints, p99", false, BubbleSizeReference::VisibleP99),
        ("prints, max", false, BubbleSizeReference::VisibleMax),
    ] {
        let mut history = LiquidityHistory::new(HeatmapConfig {
            bubble_candle_summary: candle_summary,
            bubbles: BubbleStyle {
                size_reference,
                readable_min_radius: 0.0,
                ..BubbleStyle::default()
            },
            // Room for every mark: the budget fold is not what this pins.
            max_aggression_primitives: 100_000,
            ..bubbles_only()
        });
        let mut record = |agg_id: u64, timestamp_ms: i64, price: &str, quantity: &str| {
            history.record_aggression(&Trade {
                agg_id,
                timestamp_ms,
                price: dec(price),
                quantity: dec(quantity),
                side: if agg_id % 2 == 0 {
                    Side::Buy
                } else {
                    Side::Sell
                },
            });
        };
        // Three quiet minutes of small prints over forty levels, enough
        // clusters and level-minutes for both scales to warm up.
        for index in 0..600_u64 {
            let quantity = ["1", "2", "3"][(index % 3) as usize];
            let price = (80 + index % 40).to_string();
            record(index + 1, 100 + index as i64 * 300, &price, quantity);
        }
        drop(record);
        let early: Vec<Bar> = (0..3)
            .map(|i| bar(i * 60_000, i * 60_000 + 59_999))
            .collect();
        let before = past_sizes(&history, &early, 180_000);
        assert!(!before.is_empty(), "{row}: the quiet bars draw bubbles");

        // A much busier stretch later moves the session's p99 and max.
        let mut record = |agg_id: u64, timestamp_ms: i64, price: &str, quantity: &str| {
            history.record_aggression(&Trade {
                agg_id,
                timestamp_ms,
                price: dec(price),
                quantity: dec(quantity),
                side: if agg_id % 2 == 0 {
                    Side::Buy
                } else {
                    Side::Sell
                },
            });
        };
        for index in 0..600_u64 {
            let quantity = ["20", "40", "80"][(index % 3) as usize];
            let price = (80 + index % 40).to_string();
            record(
                1_000 + index,
                240_100 + index as i64 * 300,
                &price,
                quantity,
            );
        }
        drop(record);
        let later: Vec<Bar> = (0..8)
            .map(|i| bar(i * 60_000, i * 60_000 + 59_999))
            .collect();
        // Marks still on the tape at first have settled since; the ones
        // already settled must come out unchanged.
        let after: Vec<_> = past_sizes(&history, &later, 180_000)
            .into_iter()
            .filter(|(agg_id, _)| before.iter().any(|(id, _)| id == agg_id))
            .collect();
        assert_eq!(
            after, before,
            "{row}: a bubble already drawn must keep its size"
        );
    }
}
