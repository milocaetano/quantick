use super::*;
use crate::config::HeatmapConfig;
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
    assert_eq!(percentile(&sorted, 50), Decimal::from(430));
    assert_eq!(percentile(&sorted, 90), Decimal::from(590));
    // The top, 590, is 1.83 quarter octaves over the median: the full end
    // sits 2.5 times that above it, snapped up, past the book's own 1,213.
    let scale = HeatScale::from_sample(win_sample(), &IntensityMode::VisibleP99).unwrap();
    assert_eq!(
        scale,
        HeatScale {
            floor_q: 32,
            full_q: 42
        }
    );
    assert!((scale.full() - 1448.15).abs() < 0.01, "{}", scale.full());

    // The book breathing mid-range moves an anchor less than the scale in
    // force waits for, so it stays in force.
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
        let breathed = HeatScale::from_sample(breathed, &IntensityMode::VisibleP99).unwrap();
        assert_eq!(breathed.floor_q, scale.floor_q);
        assert!(
            (breathed.full_q - scale.full_q).abs() < SCALE_HYSTERESIS_Q,
            "{breathed:?}"
        );
    }

    // Equal sizes have no spread: full is still twice the level.
    assert_eq!(
        HeatScale::from_sample(vec![Decimal::from(400); 80], &IntensityMode::VisibleP99),
        Some(HeatScale {
            floor_q: 31,
            full_q: 39
        })
    );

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
    assert_eq!(HeatScale::measure(&history), None);
    history
        .install_snapshot(0, 1, win_snapshot(1, &WIN_BIDS, &WIN_ASKS))
        .unwrap();
    assert_eq!(
        HeatScale::measure(&history),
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
    assert_eq!(scale.floor(), 256.0);
    for (size, t) in [
        (256.0, 0.0),
        (362.0, 0.2),
        (512.0, 0.4),
        (724.0, 0.6),
        (1024.0, 0.8),
        (1213.0, 0.898),
        (1448.2, 1.0),
        (2000.0, 1.0),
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
        [0, 21, 11, 18, 16, 21, 19, 16, 16, 5, 1, 0, 1, 0, 1, 0, 0]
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
    HeatScale::measure(&history)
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
        scales.push(HeatScale::measure(&history));
    }
    assert!(scales.iter().all(|scale| *scale == scales[0]), "{scales:?}");
}

fn win_history() -> LiquidityHistory {
    let mut history = LiquidityHistory::new(HeatmapConfig {
        enabled: true,
        price_grouping: Decimal::from(5),
        ..HeatmapConfig::default()
    });
    history
        .install_snapshot(0, 1, win_snapshot(1, &WIN_BIDS, &WIN_ASKS))
        .unwrap();
    history
}

/// `sizes` multiplied by `factor`.
fn scaled(sizes: &[u32], factor: u32) -> Vec<u32> {
    sizes.iter().map(|size| size * factor).collect()
}

/// The scale of a past instant is the one measured then: a book sixteen
/// times the size arriving later takes a new scale from its own instant on
/// and leaves every earlier instant's alone.
#[test]
fn a_later_book_never_changes_the_scale_of_a_past_instant() {
    let mut history = win_history();
    let first = history.heat_scale_at(0).unwrap();
    assert_eq!(Some(first), HeatScale::measure(&history));
    let (bids, asks) = (scaled(&WIN_BIDS, 16), scaled(&WIN_ASKS, 16));
    // Before a measurement is due the scale in force stays, whatever the book.
    let early = SCALE_STEP_MS - 1;
    history
        .install_snapshot(early, 2, win_snapshot(2, &bids, &asks))
        .unwrap();
    assert_eq!(history.heat_scale_at(early), Some(first));
    let late = SCALE_WINDOW_MS + SCALE_STEP_MS;
    history
        .install_snapshot(late, 3, win_snapshot(3, &bids, &asks))
        .unwrap();
    let moved = history.heat_scale_at(late).unwrap();
    assert_eq!(moved.full_q, first.full_q + 16, "four octaves up");
    for past in [-1, 0, early, late - 1] {
        assert_eq!(history.heat_scale_at(past), Some(first), "at {past}");
    }
    assert_eq!(history.heat_scale_at(i64::MAX), Some(moved));
}

/// A book that only breathes (every anchor within the hysteresis) keeps the
/// scale in force: no new step, so nothing new is coloured differently.
#[test]
fn a_breathing_book_keeps_the_scale_in_force() {
    let mut history = win_history();
    let first = history.heat_scale_at(0);
    for step in 1..=8_i64 {
        let breathed: Vec<u32> = WIN_BIDS
            .iter()
            .map(|size| size * (100 + 4 * (step as u32 % 3)) / 100)
            .collect();
        let at = step * SCALE_STEP_MS;
        history
            .install_snapshot(
                at,
                step as u64 + 1,
                win_snapshot(step as u64 + 1, &breathed, &WIN_ASKS),
            )
            .unwrap();
        assert_eq!(history.heat_scale_at(at), first, "step {step}");
    }
}

/// The trader's pinned maximum replaces every measured scale, and a new
/// capture grid starts the record again: its sizes are other sizes.
#[test]
fn a_pinned_maximum_and_a_new_grid_replace_the_measured_scale() {
    let mut history = win_history();
    let measured = history.heat_scale_at(0);
    let mut pinned = history.config().clone();
    pinned.intensity_mode = IntensityMode::Fixed(Decimal::from(1000));
    history.update_config(pinned.clone()).unwrap();
    assert_eq!(
        history.heat_scale_at(0),
        Some(HeatScale {
            floor_q: 15,
            full_q: 40
        })
    );
    pinned.intensity_mode = IntensityMode::VisibleP99;
    history.update_config(pinned).unwrap();
    assert_eq!(history.heat_scale_at(0), measured);
    history.reset_price_grouping(Decimal::from(10)).unwrap();
    assert_eq!(history.heat_scale_at(0), None);
}

/// Retention drops the steps nothing retained can read, never the one in
/// force at the retained edge.
#[test]
fn pruning_keeps_the_scale_in_force_at_the_cutoff() {
    let step = |q: i32| HeatScale {
        floor_q: q,
        full_q: q + 10,
    };
    let mut log = HeatScaleLog::default();
    for (at, q) in [(0, 0), (100_000, 4), (200_000, 8)] {
        assert!(log.due(at));
        log.record(at, step(q));
    }
    log.prune(150_000);
    assert_eq!(log.at(150_000), Some(step(4)));
    assert_eq!(log.at(0), Some(step(4)), "before the first step, the first");
    assert_eq!(log.at(200_000), Some(step(8)));
}

/// A deep book of log-normal sizes (median a quarter, nearly all under 5)
/// with `walls` far above them, from a fixed generator: one side's levels.
fn deep_side(seed: u64, walls: &[(usize, u32)]) -> Vec<f64> {
    let mut state = seed;
    let mut uniform = || {
        state = state
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        ((state >> 11) as f64 + 0.5) / (1_u64 << 53) as f64
    };
    let mut side: Vec<f64> = (0..2_000)
        .map(|_| {
            // Twelve uniforms summed: a unit normal near enough.
            let normal = (0..12).map(|_| uniform()).sum::<f64>() - 6.0;
            (0.25 * (1.4 * normal).exp()).clamp(0.001, 8.0)
        })
        .collect();
    for (index, size) in walls {
        side[*index] = f64::from(*size);
    }
    side
}

/// Share of `sizes` in the ramp's blue half (bands 1-9), its green
/// (10-11), its yellow and orange (12-14) and its white-hot top (15-16),
/// at the default gamma.
fn colour_shares(scale: &HeatScale, sizes: &[f64]) -> [f64; 4] {
    let mut counts = [0_usize; 4];
    for size in sizes {
        let band = crate::config::theme::quantize_heat(scale.intensity(*size, 1.8))
            * crate::config::theme::HEAT_LEVELS;
        counts[match band.round() as u32 {
            0..=9 => 0,
            10..=11 => 1,
            12..=14 => 2,
            _ => 3,
        }] += 1;
    }
    counts.map(|count| count as f64 / sizes.len() as f64)
}

/// The body of a book reads in the blue half of the ramp at every display
/// grouping, where a band is coloured by its largest level; only the walls
/// leave it, and only the largest reach the white top.
#[test]
fn the_book_reads_blue_and_only_walls_read_white() {
    let bids = deep_side(1, &[(140, 55), (700, 140), (1_500, 60)]);
    let asks = deep_side(2, &[(90, 90), (900, 300), (1_700, 200)]);
    let near: Vec<Decimal> = bids[..NEAR_LEVELS]
        .iter()
        .chain(&asks[..NEAR_LEVELS])
        .map(|size| Decimal::try_from(*size).unwrap())
        .collect();
    let scale = HeatScale::from_sample(near, &IntensityMode::VisibleP99).unwrap();
    for (multiple, least_blue) in [(1, 0.99), (10, 0.97), (50, 0.90)] {
        let peaks: Vec<f64> = bids
            .chunks(multiple)
            .chain(asks.chunks(multiple))
            .map(|band| band.iter().copied().fold(0.0, f64::max))
            .collect();
        let [blue, _, _, white] = colour_shares(&scale, &peaks);
        assert!(blue >= least_blue, "x{multiple}: {blue} blue on {scale:?}");
        let walls = peaks.iter().filter(|peak| **peak >= 55.0).count();
        assert!(
            white * peaks.len() as f64 <= walls as f64,
            "x{multiple}: {white} white"
        );
    }
    // The largest wall reads white; the body's own top never does.
    assert_eq!(colour_shares(&scale, &[300.0])[3], 1.0);
    assert_eq!(colour_shares(&scale, &[8.0])[0], 1.0);

    // The real mini-index book: its own largest level is its only warm one.
    let win = HeatScale::from_sample(win_sample(), &IntensityMode::VisibleP99).unwrap();
    let sizes: Vec<f64> = WIN_ASKS
        .iter()
        .chain(&WIN_BIDS)
        .map(|s| f64::from(*s))
        .collect();
    let [blue, green, warm, white] = colour_shares(&win, &sizes);
    assert!(blue > 0.98 && white == 0.0, "{blue} {green} {warm} {white}");
    assert_eq!(colour_shares(&win, &[1_213.0])[2], 1.0);
    assert_eq!(colour_shares(&win, &[1_500.0])[3], 1.0);
}
