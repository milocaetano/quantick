use super::*;
use crate::config::DisplayGrouping;

#[test]
fn cached_rows_match_exact_clipping_on_each_price_grid() {
    for multiple in [1, 2, 7] {
        let grouping = EffectiveGrouping::resolve(
            DisplayGrouping::Multiple(multiple),
            Decimal::new(5, 2),
            Decimal::ONE,
        );
        for (low, high) in [(-37, 49), (8_328_403, 8_338_117)] {
            let prices = PriceWindow::new(Decimal::new(low, 2), Decimal::new(high, 2)).unwrap();
            let mut cached = PriceRows::new(grouping, prices);
            for _ in 0..3 {
                for offset in -20..120 {
                    let bucket = Decimal::new(low + offset, 2);
                    assert_eq!(cached.get(bucket), bucket_rows(bucket, grouping, prices));
                }
            }
            assert_eq!(cached.rows.len(), 140);
        }
    }
}

/// The pre-existing reference path: a reference of one, no measured book.
fn one() -> HeatKey<'static> {
    HeatKey {
        reference: Decimal::ONE,
        scales: None,
        levels: 1,
    }
}

/// A wall of 300 among dust in a band of 432 base levels reads full on a
/// scale pinned at 181: the band is coloured by its largest level, not its
/// average of about one a level. A single level (peak equal to the
/// quantity) reads the pinned scale's band for its size.
#[test]
fn a_band_reads_its_largest_level_on_the_scale() {
    let pinned = LiquidityHistory::new(HeatmapConfig {
        intensity_mode: IntensityMode::Fixed(Decimal::from(181)),
        ..HeatmapConfig::default()
    });
    let key = HeatKey {
        reference: Decimal::ONE,
        scales: Some(&pinned),
        levels: 1,
    };
    let wall = Decimal::from(300);
    let band = wall + Decimal::new(3, 1) * Decimal::from(431);
    assert_eq!(
        key.intensity(0, band, wall, 1.8),
        1.0,
        "the wall reads full"
    );
    let scale = pinned.heat_scale_at(0).unwrap();
    for size in [Decimal::new(5, 1), Decimal::from(4), Decimal::from(300)] {
        let level = size.to_f64().unwrap();
        assert_eq!(
            key.intensity(0, size, size, 1.8),
            scale.intensity(level, 1),
            "a single level of {size}"
        );
    }
    assert!(key.intensity(0, Decimal::from(4), Decimal::from(4), 1.8) < 0.5);
}

fn drafts(count: usize) -> Vec<DraftCell> {
    (0..count)
        .map(|index| {
            // Repeated rank keys deliberately differ in fields the cap does
            // not rank, so a boundary tie must preserve the input's order.
            let key = index % 17;
            DraftCell {
                generation: (key % 3) as u64,
                side: if index.is_multiple_of(2) {
                    RestingSide::Bid
                } else {
                    RestingSide::Ask
                },
                price_bucket: Decimal::new((key % 4) as i64, 1),
                quantity: Decimal::new((key % 7 + 1) as i64, 2),
                peak: Decimal::new((key % 7 + 1) as i64, 2),
                x0: (key % 5) as f64 / 10.0,
                x1: (index + 1) as f64 / (count + 1) as f64,
                y0: 0.2,
                y1: 0.3,
                at_ms: 0,
                carried: index.is_multiple_of(3),
                time_averaged: false,
                current_book: false,
                lead_span: None,
            }
        })
        .collect()
}

#[test]
fn selection_keeps_the_stable_full_sort_prefix_and_drop_count() {
    for count in [0, 1, 4, 97, 1_024] {
        for cap in [0, 1, 3, 31, count, count + 1] {
            let mut config = HeatmapConfig {
                max_visible_cells: cap,
                ..HeatmapConfig::default()
            };
            let mut expected = drafts(count);
            if count > cap {
                expected.sort_by(|a, b| {
                    b.quantity
                        .cmp(&a.quantity)
                        .then_with(|| a.generation.cmp(&b.generation))
                        .then_with(|| a.price_bucket.cmp(&b.price_bucket))
                        .then_with(|| a.x0.total_cmp(&b.x0))
                });
                expected.truncate(cap);
            }
            let actual = finish_cells(drafts(count), one(), &config);
            config.max_visible_cells = usize::MAX;
            let (expected, _) = finish_cells(expected, one(), &config);
            assert_eq!(actual, (expected, count.saturating_sub(cap)));
        }
    }
}

#[test]
fn hidden_heat_does_not_report_a_cap_drop() {
    let config = HeatmapConfig {
        max_visible_cells: 1,
        show_liquidity: false,
        ..HeatmapConfig::default()
    };
    assert_eq!(finish_cells(drafts(97), one(), &config), (Vec::new(), 0));
}

#[test]
fn selected_percentile_matches_the_sorted_positive_rank() {
    for count in [0, 1, 2, 99, 100, 101, 10_000] {
        let values: Vec<_> = (0..count)
            .map(|index| Decimal::new(((index * 37) % 127) as i64 - 8, 3))
            .collect();
        let mut positive: Vec<_> = values
            .iter()
            .copied()
            .filter(|quantity| *quantity > Decimal::ZERO)
            .collect();
        positive.sort_unstable();
        let rank = (99 * positive.len()).div_ceil(100);
        let expected = rank
            .checked_sub(1)
            .map_or(Decimal::ZERO, |index| positive[index]);
        assert_eq!(percentile_99(values.into_iter()), expected);
    }
}

/// The cap ranked on integer keys keeps what ranking the drafts keeps, in
/// the same order, ties, mixed scales, negative and signed-zero x included.
#[test]
fn the_integer_cap_keeps_what_the_draft_ranking_keeps() {
    let drafts = || {
        (0_i64..600)
            .map(|index| DraftCell {
                generation: u64::try_from(index % 3).unwrap(),
                side: if index % 2 == 0 {
                    RestingSide::Bid
                } else {
                    RestingSide::Ask
                },
                price_bucket: Decimal::new(100 + index % 17, u32::try_from(index % 3).unwrap()),
                quantity: Decimal::new((index * 37) % 23, u32::try_from(index % 4).unwrap()),
                peak: Decimal::new((index * 37) % 23, u32::try_from(index % 4).unwrap()),
                x0: [-0.0, 0.0, -0.25, 0.5][usize::try_from(index % 4).unwrap()],
                x1: f64::from(i32::try_from((index * 11) % 7).unwrap()) / 7.0,
                y0: 0.0,
                y1: 1.0,
                at_ms: 0,
                carried: index % 5 == 0,
                time_averaged: index % 7 == 0,
                current_book: index % 11 == 0,
                lead_span: None,
            })
            .collect::<Vec<_>>()
    };
    let shape = |cells: Vec<DraftCell>| {
        cells
            .into_iter()
            .map(|cell| {
                (
                    cell.generation,
                    cell.price_bucket,
                    cell.quantity,
                    cell.x0.to_bits(),
                    cell.x1.to_bits(),
                    cell.carried,
                )
            })
            .collect::<Vec<_>>()
    };
    for current_first in [false, true] {
        for limit in [0, 1, 299, 599] {
            assert_eq!(
                shape(keep_strongest(drafts(), limit, current_first)),
                shape(rank_drafts(drafts(), limit, current_first)),
                "limit {limit}, current first {current_first}"
            );
        }
    }
}

/// A book recorded from 0 and kept only from 9,000 under a one-second
/// retention: the evicted stretch says so, and only the stretch before the
/// recording began reads as before capture. Never an unexplained hole.
#[test]
fn evicted_history_is_labelled_apart_from_before_capture() {
    use quantick_orderbook::{BookCoverage, BookDelta, BookLevel, BookSnapshot};
    let level = |price: i64, quantity: i64| {
        BookLevel::new(Decimal::from(price), Decimal::from(quantity)).unwrap()
    };
    let mut history = LiquidityHistory::new(HeatmapConfig {
        enabled: true,
        retention_ms: 1_000,
        price_grouping: Decimal::ONE,
        ..HeatmapConfig::default()
    });
    let snapshot = BookSnapshot::new(
        10,
        vec![level(99, 2), level(100, 3)],
        vec![level(101, 4), level(102, 5)],
        BookCoverage::Full,
    );
    history.install_snapshot(2_000, 1, snapshot).unwrap();
    for (step, at_ms) in (2_500..=10_000).step_by(500).enumerate() {
        let id = 11 + step as u64;
        let delta = BookDelta::new(id, id, vec![level(100, 3 + step as i64 % 4)], vec![]);
        history.apply_delta(at_ms, &delta).unwrap();
    }
    let eviction = history
        .book_eviction()
        .expect("retention evicted the front");
    assert_eq!(eviction.captured_from_ms, 2_000);
    assert_eq!(eviction.retained_from_ms, 9_000);
    let locate = |time_ms: i64| Some(time_ms as f64 / 10_000.0);
    let gaps = book_gaps(&history, 0, 10_000, locate);
    let spans: Vec<_> = gaps
        .iter()
        .map(|gap| (gap.reason.as_str(), gap.x0, gap.x1))
        .collect();
    assert_eq!(
        spans,
        [(BEFORE_CAPTURE, 0.0, 0.2), (HISTORY_EVICTED, 0.2, 0.9),]
    );
    assert!(gaps.iter().all(GapPrimitive::precedes_capture));
}
