use super::*;
use crate::config::DisplayGrouping;
use crate::config::theme::PRESENCE_INTENSITY;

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

/// A key on a history that has measured no book.
fn unmeasured(history: &LiquidityHistory) -> HeatKey<'_> {
    HeatKey {
        scales: history,
        row_levels: 1,
    }
}

/// Before any book was measured a band reads the presence band, whatever
/// its size, so nothing else drawn and no pan can move it.
#[test]
fn an_unmeasured_band_reads_presence_whatever_its_size() {
    let history = LiquidityHistory::new(HeatmapConfig::default());
    let key = unmeasured(&history);
    for size in [Decimal::new(5, 1), Decimal::from(4), Decimal::from(300_000)] {
        assert_eq!(key.intensity(0, size, size), PRESENCE_INTENSITY, "{size}");
    }
    assert_eq!(key.intensity(0, Decimal::ZERO, Decimal::ZERO), 0.0);
}

/// A wall of 300 among dust in a band of 432 base levels reads full on a
/// scale pinned at 181: the band is coloured by its largest level, not its
/// average of about one a level. A single level (peak equal to the
/// quantity) reads the pinned scale's band for its size.
#[test]
fn a_band_reads_its_largest_level_on_the_scale() {
    let pinned = LiquidityHistory::new(HeatmapConfig {
        intensity_mode: crate::config::IntensityMode::Fixed(Decimal::from(181)),
        ..HeatmapConfig::default()
    });
    let key = HeatKey {
        scales: &pinned,
        row_levels: 1,
    };
    let wall = Decimal::from(300);
    let band = wall + Decimal::new(3, 1) * Decimal::from(431);
    assert_eq!(key.intensity(0, band, wall), 1.0, "the wall reads full");
    let scale = pinned.heat_scale_at(0).unwrap();
    for size in [Decimal::new(5, 1), Decimal::from(4), Decimal::from(300)] {
        let level = size.to_f64().unwrap();
        assert_eq!(
            key.intensity(0, size, size),
            scale.intensity(level),
            "a single level of {size}"
        );
    }
    assert!(key.intensity(0, Decimal::from(4), Decimal::from(4)) < 0.5);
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
    let history = LiquidityHistory::new(HeatmapConfig::default());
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
            let actual = finish_capped(
                drafts(count),
                unmeasured(&history),
                &config,
                config.max_visible_cells,
            );
            config.max_visible_cells = usize::MAX;
            let (expected, _) = finish_capped(
                expected,
                unmeasured(&history),
                &config,
                config.max_visible_cells,
            );
            assert_eq!(actual, (expected, count.saturating_sub(cap)));
        }
    }
}

#[test]
fn hidden_heat_does_not_report_a_cap_drop() {
    let history = LiquidityHistory::new(HeatmapConfig::default());
    let config = HeatmapConfig {
        max_visible_cells: 1,
        show_liquidity: false,
        ..HeatmapConfig::default()
    };
    assert_eq!(
        finish_capped(
            drafts(97),
            unmeasured(&history),
            &config,
            config.max_visible_cells
        ),
        (Vec::new(), 0)
    );
}

/// A book recorded from 2,000 whose front was evicted, by a one-second
/// retention or by the cap on kept runs: the evicted stretch says so, and
/// only the stretch before the recording began reads as before capture.
/// Never an unexplained hole, never an empty book.
#[test]
fn evicted_history_is_labelled_apart_from_before_capture() {
    for (case, retention_ms, max_history_runs, retained) in [
        ("retention", 1_000, 500_000, Some(9_000)),
        ("run cap", crate::config::DEFAULT_RETENTION_MS, 4, None),
    ] {
        evicted_history_is_labelled(case, retention_ms, max_history_runs, retained);
    }
}

fn evicted_history_is_labelled(
    case: &str,
    retention_ms: i64,
    max_history_runs: usize,
    retained: Option<i64>,
) {
    use quantick_orderbook::{BookCoverage, BookDelta, BookLevel, BookSnapshot};
    let level = |price: i64, quantity: i64| {
        BookLevel::new(Decimal::from(price), Decimal::from(quantity)).unwrap()
    };
    let mut history = LiquidityHistory::new(HeatmapConfig {
        enabled: true,
        retention_ms,
        max_history_runs,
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
        .unwrap_or_else(|| panic!("{case}: the front was evicted"));
    assert_eq!(eviction.captured_from_ms, 2_000, "{case}");
    let retained_ms = eviction.retained_from_ms;
    assert!(retained_ms > 2_000, "{case}: {retained_ms}");
    if let Some(retained) = retained {
        assert_eq!(retained_ms, retained, "{case}");
    }
    let locate = |time_ms: i64| Some(time_ms as f64 / 10_000.0);
    let gaps = book_gaps(&history, 0, 10_000, None, locate);
    let spans: Vec<_> = gaps
        .iter()
        .map(|gap| (gap.reason.as_str(), gap.x0, gap.x1))
        .collect();
    assert_eq!(
        spans,
        [
            (BEFORE_CAPTURE, 0.0, 0.2),
            (HISTORY_EVICTED, 0.2, retained_ms as f64 / 10_000.0),
        ],
        "{case}"
    );
    assert!(gaps.iter().all(GapPrimitive::precedes_capture), "{case}");

    // Heat a bar kept from before the cutoff is not marked as evicted.
    let held = book_gaps(&history, 0, 10_000, Some(2_200), locate);
    let spans: Vec<_> = held.iter().map(|gap| (gap.x0, gap.x1)).collect();
    assert_eq!(spans, [(0.0, 0.2), (0.2, 0.22)], "{case}: held from 2200");
}
