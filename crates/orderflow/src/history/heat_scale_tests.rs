use super::*;
use crate::config::{HeatmapConfig, IntensityMode};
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

fn win_scale() -> HeatScale {
    HeatScale::from_sample(win_sample()).unwrap()
}

#[test]
fn heat_scale_golden() {
    let scale = win_scale();
    // Sixteenths of an octave: 140 is the median, 430 lots; the wall begins
    // 2.73 spreads (430 to 590) above it, at 1,024 lots.
    assert_eq!(
        scale,
        HeatScale {
            cuts: [
                129, 132, 134, 136, 137, 139, 140, 141, 143, 145, 147, 147, 149, 152, 164
            ],
            wall: 160,
        }
    );
    assert_eq!(HeatScale::from_sample(Vec::new()), None);
    assert_eq!(
        HeatScale::from_sample(vec![Decimal::ZERO, Decimal::from(-1)]),
        None
    );

    // The pinned scale at gamma 1: sixteen equal log steps under the maximum.
    let pinned = HeatScale::pinned(Decimal::from(1024), 1.0).unwrap();
    assert_eq!(
        (pinned.cuts[0], pinned.cuts[7], pinned.wall),
        (73, 115, 157)
    );
    assert_eq!(pinned.band(1024.0, 1), 16);
    assert_eq!(pinned.band(1024.0 / 64.0, 1), 1);
    assert_eq!(pinned.band(1024.0 / 8.0, 1), 8);
    assert_eq!(HeatScale::pinned(Decimal::ZERO, 1.0), None);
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
    assert_eq!(HeatScale::measure(&history), Some(win_scale()));
}

/// Share of `bands` in the ramp's blue half (1-9), its green (10-11), its
/// yellow and orange (12-14) and its white top (15-16).
fn colour_shares(bands: &[u32]) -> [f64; 4] {
    let mut counts = [0_usize; 4];
    for band in bands {
        counts[match band {
            0..=9 => 0,
            10..=11 => 1,
            12..=14 => 2,
            _ => 3,
        }] += 1;
    }
    counts.map(|count| count as f64 / bands.len() as f64)
}

/// The largest level of each run of `levels` consecutive levels.
fn band_peaks(side: &[f64], levels: usize) -> Vec<f64> {
    side.chunks(levels)
        .map(|band| band.iter().copied().fold(0.0, f64::max))
        .collect()
}

/// One side of a deep book of log-normal sizes (median a quarter) from a
/// fixed generator, with `walls` set far above them.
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
            0.25 * (1.4 * normal).exp()
        })
        .collect();
    for (index, size) in walls {
        side[*index] = f64::from(*size);
    }
    side
}

/// Each stretch of the ramp holds its share of the book at every display
/// grouping: about two thirds blue, a fifth green, a tenth yellow and
/// orange, and the white top for the largest few in a hundred and every
/// wall. Rows are a book and how many levels a band groups.
#[test]
fn each_stretch_of_the_ramp_holds_its_share_of_the_book() {
    let bids = deep_side(1, &[(140, 55), (700, 140), (1_500, 60)]);
    let asks = deep_side(2, &[(90, 90), (900, 300), (1_700, 200)]);
    let near: Vec<Decimal> = bids[..NEAR_LEVELS]
        .iter()
        .chain(&asks[..NEAR_LEVELS])
        .map(|size| Decimal::try_from(*size).unwrap())
        .collect();
    let deep = HeatScale::from_sample(near).unwrap();
    let win_sides: [Vec<f64>; 2] =
        [&WIN_BIDS[..], &WIN_ASKS[..]].map(|side| side.iter().map(|s| f64::from(*s)).collect());
    for (book, scale, sides, levels, tolerance) in [
        ("deep", deep, [&bids, &asks], 1, 0.05),
        ("deep", deep, [&bids, &asks], 10, 0.08),
        ("deep", deep, [&bids, &asks], 50, 0.25),
        ("WIN", win_scale(), [&win_sides[0], &win_sides[1]], 1, 0.08),
        ("WIN", win_scale(), [&win_sides[0], &win_sides[1]], 5, 0.25),
        ("WIN", win_scale(), [&win_sides[0], &win_sides[1]], 10, 0.3),
    ] {
        let bands: Vec<u32> = sides
            .iter()
            .flat_map(|side| band_peaks(side, levels))
            .map(|peak| scale.band(peak, levels as u32))
            .collect();
        let shares = colour_shares(&bands);
        println!("{book} x{levels}: {shares:.3?}");
        for (share, target) in shares.iter().zip([0.65, 0.21, 0.12, 0.02]) {
            assert!(
                (share - target).abs() <= tolerance,
                "{book} x{levels}: {shares:.3?}"
            );
        }
    }
    // Every wall reads the white top at every grouping; the body's usual
    // largest level in a wide band does not.
    for levels in [1, 10, 50, 200, 1_000] {
        for wall in [55.0, 90.0, 300.0] {
            assert_eq!(deep.band(wall, levels), 16, "{wall} x{levels}");
        }
        assert_eq!(win_scale().band(1_213.0, levels), 16, "x{levels}");
    }
    assert!(deep.band(4.0, 50) <= 9, "{}", deep.band(4.0, 50));
    assert!(deep.band(4.0, 1) >= 12);
}

/// A larger level never reads cooler, and the same largest level never
/// reads warmer in a wider band.
#[test]
fn a_band_reads_its_largest_level_among_bands_that_wide() {
    let scale = win_scale();
    let mut size = 10.0;
    let mut last = [1_u32; 4];
    while size < 3_000.0 {
        let bands = [1, 2, 10, 100].map(|levels| scale.band(size, levels));
        for (index, band) in bands.iter().enumerate() {
            assert!((1..=16).contains(band) && *band >= last[index], "{size}");
            assert!(index == 0 || *band <= bands[index - 1], "{size}: {bands:?}");
        }
        last = bands;
        size *= 1.03;
    }
    assert_eq!(last, [16; 4]);
    assert_eq!(scale.band(0.0, 1), 1);
    assert_eq!(scale.band(f64::NAN, 1), 1);
    assert_eq!(scale.intensity(430.0, 1), 7.0 / 16.0);

    // A book of one size has no ranks to tell apart: it reads mid-ramp, and
    // only a level well over it is a wall.
    let flat = HeatScale::from_sample(vec![Decimal::from(400); 80]).unwrap();
    assert_eq!(flat.band(400.0, 1), 7);
    assert_eq!(flat.band(700.0, 1), 16);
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

fn sizes(snapshot: &BookSnapshot) -> Vec<Decimal> {
    snapshot
        .bids()
        .iter()
        .chain(snapshot.asks())
        .map(|level| level.quantity())
        .collect()
}

/// A deep book's far dust and far round-number walls never set the scale:
/// only the levels nearest the touch do, and a book no deeper than the near
/// band is measured whole.
#[test]
fn the_scale_ignores_the_book_beyond_the_near_band() {
    let near = measured(deep_snapshot(NEAR_LEVELS, 0, 0, 0)).unwrap();
    let deep = deep_snapshot(NEAR_LEVELS, 1_600, 1, 100_000);
    assert_ne!(
        HeatScale::from_sample(sizes(&deep)),
        Some(near),
        "the far book must be able to move a whole-book scale"
    );
    assert_eq!(measured(deep), Some(near));
    for count in [WIN_BIDS.len(), NEAR_LEVELS] {
        let snapshot = deep_snapshot(count, 0, 0, 0);
        let whole = HeatScale::from_sample(sizes(&snapshot));
        assert_eq!(measured(snapshot), whole, "{count} levels a side");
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
        let at = SCALE_STEP_MS * update as i64;
        history
            .install_snapshot(at, update + 1, win_snapshot(update + 1, book, asks))
            .unwrap();
        scales.push(history.heat_scale_at(at));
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
    assert_eq!(first, win_scale());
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
    assert_eq!(moved.wall, first.wall + 64, "four octaves up");
    for past in [-1, 0, early, late - 1] {
        assert_eq!(history.heat_scale_at(past), Some(first), "at {past}");
    }
    assert_eq!(history.heat_scale_at(i64::MAX), Some(moved));
}

/// A book that only breathes (every cut within the hysteresis) keeps the
/// scale in force: no new step, so nothing new is coloured differently.
#[test]
fn a_breathing_book_keeps_the_scale_in_force() {
    let mut history = win_history();
    let first = history.heat_scale_at(0);
    for step in 1..=8_i64 {
        let breathe = |sizes: &[u32]| -> Vec<u32> {
            sizes
                .iter()
                .map(|size| size * (100 + 3 * (step as u32 % 3)) / 100)
                .collect()
        };
        let at = step * SCALE_STEP_MS;
        history
            .install_snapshot(
                at,
                step as u64 + 1,
                win_snapshot(step as u64 + 1, &breathe(&WIN_BIDS), &breathe(&WIN_ASKS)),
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
        HeatScale::pinned(Decimal::from(1000), pinned.gamma)
    );
    pinned.intensity_mode = IntensityMode::VisibleP99;
    history.update_config(pinned).unwrap();
    assert_eq!(history.heat_scale_at(0), measured);
    history.reset_price_grouping(Decimal::from(10)).unwrap();
    assert_eq!(history.heat_scale_at(0), None);
}

/// Retention drops the steps nothing retained can read, never the one in
/// force at the retained edge; a step within the hysteresis is not taken.
#[test]
fn pruning_keeps_the_scale_in_force_at_the_cutoff() {
    let step = |q: i32| HeatScale {
        cuts: [q; 15],
        wall: q + 10,
    };
    let mut log = HeatScaleLog::default();
    for (at, q) in [
        (0, 0),
        (50_000, SCALE_HYSTERESIS - 1),
        (100_000, 4),
        (200_000, 8),
    ] {
        assert!(log.due(at));
        log.record(at, step(q));
    }
    assert_eq!(log.at(60_000), Some(step(0)), "under the hysteresis");
    log.prune(150_000);
    assert_eq!(log.at(150_000), Some(step(4)));
    assert_eq!(log.at(0), Some(step(4)), "before the first step, the first");
    assert_eq!(log.at(200_000), Some(step(8)));
}
