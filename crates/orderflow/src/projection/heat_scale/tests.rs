use super::*;
use quantick_orderbook::{BookCoverage, BookLevel, BookSnapshot};

/// A real B3 mini-index book, lots per 5-point level: 74 asks ascending from
/// the touch, then 72 bids descending from the touch.
pub(crate) const WIN_ASKS: [u32; 74] = [
    79, 151, 321, 378, 434, 418, 422, 410, 455, 401, 470, 451, 517, 583, 558, 705, 664, 430, 487,
    529, 592, 527, 525, 514, 499, 478, 428, 524, 445, 456, 420, 386, 405, 367, 450, 362, 520, 460,
    557, 463, 566, 533, 509, 640, 420, 374, 645, 342, 459, 345, 520, 385, 421, 465, 358, 299, 671,
    399, 513, 344, 378, 348, 546, 258, 489, 376, 582, 333, 319, 275, 359, 291, 593, 391,
];
pub(crate) const WIN_BIDS: [u32; 72] = [
    15, 178, 339, 310, 259, 249, 345, 363, 524, 501, 604, 492, 583, 980, 588, 547, 590, 469, 578,
    466, 483, 565, 579, 651, 537, 535, 405, 434, 731, 585, 580, 434, 447, 1213, 374, 407, 483, 511,
    377, 331, 365, 407, 367, 577, 371, 317, 339, 356, 315, 313, 301, 282, 433, 607, 252, 327, 272,
    270, 289, 288, 326, 359, 289, 623, 341, 257, 290, 508, 484, 436, 263, 326,
];

/// The best bid; the best ask is one 5-point level above it.
pub(crate) const WIN_TOUCH: i64 = 99_995;

/// `bids` descending and `asks` ascending from the touch, 5 points apart.
pub(crate) fn win_snapshot(update_id: u64, bids: &[u32], asks: &[u32]) -> BookSnapshot {
    let levels = |sizes: &[u32], from: i64, step: i64| -> Vec<BookLevel> {
        sizes
            .iter()
            .enumerate()
            .map(|(index, size)| {
                BookLevel::new(
                    Decimal::from(from + step * index as i64),
                    Decimal::from(*size),
                )
                .unwrap()
            })
            .collect()
    };
    BookSnapshot::new(
        update_id,
        levels(bids, WIN_TOUCH, -5),
        levels(asks, WIN_TOUCH + 5, 5),
        BookCoverage::Full,
    )
}

fn win_sample() -> Vec<Decimal> {
    WIN_ASKS
        .iter()
        .chain(&WIN_BIDS)
        .map(|size| Decimal::from(*size))
        .collect()
}

#[test]
fn heat_scale_golden() {
    let mut sorted = win_sample();
    sorted.sort_unstable();
    assert_eq!(percentile(&sorted, 10), Decimal::from(288));
    assert_eq!(percentile(&sorted, 99), Decimal::from(980));
    let scale = HeatScale::from_sample(win_sample(), &IntensityMode::VisibleP99).unwrap();
    assert_eq!(
        scale,
        HeatScale {
            floor_q: 32,
            full_q: 40
        }
    );
    assert_eq!(scale.full(), 1024.0);

    // The book breathing mid-range does not move the anchors.
    let (p20, p80) = (percentile(&sorted, 20), percentile(&sorted, 80));
    for factor in [Decimal::new(11, 1), Decimal::new(9, 1)] {
        let breathed = win_sample()
            .into_iter()
            .map(|size| {
                if (p20..=p80).contains(&size) {
                    size * factor
                } else {
                    size
                }
            })
            .collect();
        assert_eq!(
            HeatScale::from_sample(breathed, &IntensityMode::VisibleP99),
            Some(scale)
        );
    }

    assert_eq!(
        HeatScale::from_sample(Vec::new(), &IntensityMode::Fixed(Decimal::from(1000))),
        Some(HeatScale {
            floor_q: 15,
            full_q: 40
        })
    );
    assert_eq!(
        HeatScale::from_sample(Vec::new(), &IntensityMode::VisibleP99),
        None
    );
}

#[test]
fn the_scale_is_measured_on_the_whole_newest_book() {
    let mut history = LiquidityHistory::new(HeatmapConfig {
        enabled: true,
        price_grouping: Decimal::from(5),
        ..HeatmapConfig::default()
    });
    assert_eq!(HeatScale::measure(&history, history.config()), None);
    history
        .install_snapshot(0, 1, win_snapshot(1, &WIN_BIDS, &WIN_ASKS))
        .unwrap();
    assert_eq!(
        HeatScale::measure(&history, history.config()),
        HeatScale::from_sample(win_sample(), &IntensityMode::VisibleP99)
    );
}

/// The band a size per level paints on `scale` at gamma 1, 1 through 16.
fn band(scale: &HeatScale, per_level: f64) -> u32 {
    let intensity = crate::config::theme::quantize_heat(scale.intensity(per_level, 1.0));
    (intensity * crate::config::theme::HEAT_LEVELS).round() as u32
}

#[test]
fn mapping_golden() {
    let scale = HeatScale::from_sample(win_sample(), &IntensityMode::VisibleP99).unwrap();
    assert_eq!((scale.floor(), scale.full()), (256.0, 1024.0));
    for (size, t) in [
        (256.0, 0.0),
        (362.0, 0.25),
        (512.0, 0.5),
        (724.0, 0.75),
        (1024.0, 1.0),
        (1213.0, 1.0),
    ] {
        let position = scale.position(size);
        assert!((position - t).abs() < 0.005, "{size}: {position}");
    }
    // The floor itself paints the presence band.
    assert_eq!(
        scale.intensity(256.0, 1.0),
        crate::config::theme::PRESENCE_INTENSITY
    );
    let mut census = [0_u32; 17];
    for size in WIN_ASKS.iter().chain(&WIN_BIDS) {
        census[band(&scale, f64::from(*size)) as usize] += 1;
    }
    assert_eq!(
        census,
        [0, 19, 6, 14, 17, 10, 14, 17, 17, 15, 8, 5, 2, 0, 0, 1, 1]
    );
    assert!(census.iter().filter(|count| **count > 0).count() >= 12);
}

/// Doubling a size moves it the same number of bands wherever it sits, on
/// the widest scale (eight octaves) and the narrowest (two).
#[test]
fn equal_ratios_are_equal_steps() {
    for scale in [
        HeatScale {
            floor_q: 8,
            full_q: 40,
        },
        HeatScale {
            floor_q: 32,
            full_q: 40,
        },
    ] {
        let span = f64::from(scale.full_q - scale.floor_q);
        let expected = (crate::config::theme::HEAT_LEVELS as f64 * 4.0 / span).round() as i64;
        let mut size = scale.floor();
        while size * 2.0 <= scale.full() {
            let step = i64::from(band(&scale, size * 2.0)) - i64::from(band(&scale, size));
            assert!((step - expected).abs() <= 1, "{scale:?} at {size}: {step}");
            size *= 1.07;
        }
    }
}

/// `count` levels a side cycling through the WIN sizes from the touch out,
/// then `far` more levels of `far_size` beyond them, with a `wall` at the
/// outermost level.
fn deep_snapshot(count: usize, far: usize, far_size: u32, wall: u32) -> BookSnapshot {
    let side = |sizes: &[u32], from: i64, step: i64| -> Vec<BookLevel> {
        (0..count + far)
            .map(|index| {
                let size = if index + 1 == count + far && far > 0 {
                    wall
                } else if index < count {
                    sizes[index % sizes.len()]
                } else {
                    far_size
                };
                let price = Decimal::from(from + step * index as i64);
                BookLevel::new(price, Decimal::from(size)).unwrap()
            })
            .collect()
    };
    BookSnapshot::new(
        1,
        side(&WIN_BIDS, WIN_TOUCH, -5),
        side(&WIN_ASKS, WIN_TOUCH + 5, 5),
        BookCoverage::Full,
    )
}

fn measured(snapshot: BookSnapshot) -> Option<HeatScale> {
    let mut history = LiquidityHistory::new(HeatmapConfig {
        enabled: true,
        price_grouping: Decimal::from(5),
        ..HeatmapConfig::default()
    });
    history.install_snapshot(0, 1, snapshot).unwrap();
    HeatScale::measure(&history, history.config())
}

/// A deep book's far dust and far round-number walls never set the scale:
/// only the levels nearest the touch do, so the liquidity a trader reads
/// is not pushed up the ramp by a floor of distant dust.
#[test]
fn the_scale_ignores_the_book_beyond_the_near_band() {
    let near = measured(deep_snapshot(NEAR_LEVELS, 0, 0, 0)).unwrap();
    let deep = deep_snapshot(NEAR_LEVELS, 1_600, 1, 100_000);
    let whole: Vec<Decimal> = deep
        .bids()
        .iter()
        .chain(deep.asks())
        .map(|level| level.quantity())
        .collect();
    let whole = HeatScale::from_sample(whole, &IntensityMode::VisibleP99).unwrap();
    assert_ne!(
        whole, near,
        "the far book must be able to move a whole-book scale"
    );
    assert_eq!(measured(deep), Some(near));
}

/// A book no deeper than the near band reads exactly as the whole book did.
#[test]
fn a_book_inside_the_near_band_is_measured_whole() {
    for count in [WIN_BIDS.len(), NEAR_LEVELS] {
        let snapshot = deep_snapshot(count, 0, 0, 0);
        let whole: Vec<Decimal> = snapshot
            .bids()
            .iter()
            .chain(snapshot.asks())
            .map(|level| level.quantity())
            .collect();
        assert_eq!(
            measured(snapshot),
            HeatScale::from_sample(whole, &IntensityMode::VisibleP99)
        );
    }
}

/// A shallow book (MT5 sends about ten levels a side) whose biggest level
/// comes and goes each update must not move the scale: every band would
/// change colour at once and the book would blink.
#[test]
fn a_wall_that_comes_and_goes_does_not_move_the_scale() {
    let mut history = LiquidityHistory::new(HeatmapConfig {
        enabled: true,
        price_grouping: Decimal::from(5),
        ..HeatmapConfig::default()
    });
    let bids = &WIN_BIDS[..10];
    let asks = &WIN_ASKS[..10];
    let mut walled_bids = bids.to_vec();
    walled_bids[3] = 5_000;
    let mut scales = Vec::new();
    for update in 0..6_u64 {
        let book = if update % 2 == 0 {
            walled_bids.as_slice()
        } else {
            bids
        };
        history
            .install_snapshot(
                1_000 * update as i64,
                update + 1,
                win_snapshot(update + 1, book, asks),
            )
            .unwrap();
        scales.push(HeatScale::measure(&history, history.config()));
    }
    assert!(scales.iter().all(|scale| *scale == scales[0]), "{scales:?}");
}
