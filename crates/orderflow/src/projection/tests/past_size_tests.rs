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

/// One print, buyers on even ids and sellers on odd.
fn record(
    history: &mut LiquidityHistory,
    agg_id: u64,
    timestamp_ms: i64,
    price: &str,
    quantity: &str,
) {
    history.record_aggression(&Trade {
        agg_id,
        timestamp_ms,
        price: dec(price),
        quantity: dec(quantity),
        side: if agg_id.is_multiple_of(2) {
            Side::Buy
        } else {
            Side::Sell
        },
    });
}

#[test]
fn later_prints_never_resize_a_drawn_bubble() {
    // The shipped `default` look (crates/ui-egui/config/bubbles.toml): the
    // candle summary on, half-second clusters, dust merged over 1.5 s, the
    // preset's radii and the default primitive budget.
    let default_look = |candle_summary| HeatmapConfig {
        bubble_candle_summary: candle_summary,
        bubble_cluster_ms: 500,
        bubble_dust_merge_ms: 1_500,
        bubbles: BubbleStyle {
            size_reference: BubbleSizeReference::VisibleP99,
            min_radius: 2.1885,
            readable_min_radius: 5.7295,
            max_radius: 15.0,
            ..BubbleStyle::default()
        },
        max_aggression_primitives: HeatmapConfig::default().max_aggression_primitives,
        ..bubbles_only()
    };
    let bare = |candle_summary, size_reference| HeatmapConfig {
        bubble_candle_summary: candle_summary,
        bubbles: BubbleStyle {
            size_reference,
            readable_min_radius: 0.0,
            ..BubbleStyle::default()
        },
        // Room for every mark: the budget fold is not what these rows pin.
        max_aggression_primitives: 100_000,
        ..bubbles_only()
    };
    for (row, config) in [
        ("default look", default_look(true)),
        // Without pies the dust merge reaches the drawn prints. Room for
        // every mark: the budget fold regroups on mark count, not on the scale.
        (
            "default look, no summary",
            HeatmapConfig {
                max_aggression_primitives: 100_000,
                ..default_look(false)
            },
        ),
        ("pies, p99", bare(true, BubbleSizeReference::VisibleP99)),
        ("pies, max", bare(true, BubbleSizeReference::VisibleMax)),
        ("prints, p99", bare(false, BubbleSizeReference::VisibleP99)),
        ("prints, max", bare(false, BubbleSizeReference::VisibleMax)),
    ] {
        let mut history = LiquidityHistory::new(config);
        // Three quiet minutes of small prints over forty levels, four in a row
        // on each (dust the default look may merge), enough clusters and
        // level-minutes for both scales to warm up.
        for index in 0..600_u64 {
            let quantity = ["1", "2", "3"][(index % 3) as usize];
            let price = (80 + (index / 4) % 40).to_string();
            record(
                &mut history,
                index + 1,
                100 + index as i64 * 300,
                &price,
                quantity,
            );
        }
        let early: Vec<Bar> = (0..3)
            .map(|i| bar(i * 60_000, i * 60_000 + 59_999))
            .collect();
        let before = past_sizes(&history, &early, 180_000);
        assert!(!before.is_empty(), "{row}: the quiet bars draw bubbles");

        // A much busier stretch later moves the session's p99 and max.
        for index in 0..600_u64 {
            let quantity = ["20", "40", "80"][(index % 3) as usize];
            let price = (80 + index % 40).to_string();
            record(
                &mut history,
                1_000 + index,
                240_100 + index as i64 * 300,
                &price,
                quantity,
            );
        }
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

#[test]
fn a_sliding_lane_never_regroups_or_resizes_a_bubble_it_still_shows() {
    // The shipped `default` look: half-second clusters, dust merged over 1.5 s.
    let config = HeatmapConfig {
        bubble_candle_summary: true,
        bubble_cluster_ms: 500,
        bubble_dust_merge_ms: 1_500,
        bubbles: BubbleStyle {
            size_reference: BubbleSizeReference::VisibleP99,
            min_radius: 2.1885,
            readable_min_radius: 5.7295,
            max_radius: 15.0,
            ..BubbleStyle::default()
        },
        max_aggression_primitives: 100_000,
        ..bubbles_only()
    };
    let mut history = LiquidityHistory::new(config);
    // Dense prints on three levels, both sides, sizes from dust to readable.
    for index in 0..400_u64 {
        let quantity = ["1", "2", "7", "1", "30"][(index % 5) as usize];
        let price = (99 + index % 3).to_string();
        record(
            &mut history,
            index + 1,
            1_000 + index as i64 * 70,
            &price,
            quantity,
        );
    }
    let closed = [bar(-20_000, -10_001), bar(-10_000, -1)];
    // What the painter reads of each lane bubble, by its prints.
    let lane = |now_ms: i64| {
        let timeline = BarTimeline::from_bars(0, &closed, None, live(now_ms, &closed));
        let prices = PriceWindow::new(dec("90"), dec("110")).unwrap();
        project(&history, &timeline, prices)
            .aggressions
            .iter()
            .filter(|mark| mark.live)
            .map(|mark| {
                (
                    mark.agg_ids.clone(),
                    (
                        mark.first_timestamp_ms,
                        mark.size,
                        mark.quantity,
                        mark.buy_share,
                    ),
                )
            })
            .collect::<std::collections::BTreeMap<_, _>>()
    };
    let first = lane(29_000);
    assert!(first.len() > 10, "the lane draws bubbles");
    for step in 1..=12_i64 {
        let now = 29_000 + step * 137;
        let next = lane(now);
        // Clear of the left edge, where the oldest prints leave the lane.
        let start = next.values().map(|mark| mark.0).min().unwrap_or(i64::MAX);
        for (ids, mark) in first.iter().filter(|(_, mark)| mark.0 > start + 3_000) {
            assert_eq!(
                next.get(ids),
                Some(mark),
                "step {step}: bubble {ids:?} keeps its prints and size"
            );
        }
    }
}
