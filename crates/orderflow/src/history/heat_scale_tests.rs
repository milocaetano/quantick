use super::*;
use crate::LiquidityHistory;
use crate::config::{HeatmapConfig, IntensityMode};
use crate::heat_profile::{CALM_HEAT_PROFILE, DEFAULT_HEAT_PROFILE, HeatProfile};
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

/// The default profile's cuts.
const DEFAULT: BandRanks = DEFAULT_HEAT_PROFILE.band_ranks;
/// The calm profile's cuts.
const CALM: BandRanks = CALM_HEAT_PROFILE.band_ranks;

fn win_scale() -> HeatScale {
    HeatScale::from_sample(win_sample(), DEFAULT).unwrap()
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
            ranks: DEFAULT,
        }
    );
    assert_eq!(HeatScale::from_sample(Vec::new(), DEFAULT), None);
    assert_eq!(
        HeatScale::from_sample(vec![Decimal::ZERO, Decimal::from(-1)], DEFAULT),
        None
    );

    // The pinned scale at gamma 1: sixteen equal log steps under the maximum.
    let pinned = HeatScale::pinned(Decimal::from(1024), 1.0, DEFAULT).unwrap();
    assert_eq!(
        (pinned.cuts[0], pinned.cuts[7], pinned.wall),
        (73, 115, 157)
    );
    assert_eq!(pinned.band(1024.0), 16);
    assert_eq!(pinned.band(1024.0 / 64.0), 1);
    assert_eq!(pinned.band(1024.0 / 8.0), 8);
    assert_eq!(HeatScale::pinned(Decimal::ZERO, 1.0, DEFAULT), None);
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
fn ramp_shares(bands: &[u32]) -> [f64; 4] {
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

/// Share of `bands` near the ground (1-2), in the dim blues (3-5), lit
/// (6-16) and at the white top (15-16, also counted lit).
fn calm_shares(bands: &[u32]) -> [f64; 4] {
    let share = |pick: fn(u32) -> bool| {
        bands.iter().filter(|band| pick(**band)).count() as f64 / bands.len() as f64
    };
    [
        share(|band| band <= 2),
        share(|band| (3..=5).contains(&band)),
        share(|band| band >= 6),
        share(|band| band >= 15),
    ]
}

/// A real depth fixture (`tests/fixtures`): each snapshot's bids and asks,
/// touch first, counted in `unit`s of the book's size.
pub(crate) fn real_book(source: &str, unit: &str) -> Vec<[Vec<u32>; 2]> {
    let unit: Decimal = unit.parse().unwrap();
    let sides: Vec<Vec<u32>> = source
        .lines()
        .filter(|line| !line.starts_with('#'))
        .map(|line| {
            line.split(' ')
                .skip(2)
                .map(|size| (size.parse::<Decimal>().unwrap() / unit).to_u32().unwrap())
                .collect()
        })
        .collect();
    sides
        .chunks(2)
        .map(|pair| [pair[0].clone(), pair[1].clone()])
        .collect()
}

/// Binance BTCUSDT perpetual, 200 levels a side, counted in thousandths of
/// a coin.
pub(crate) fn btc_books() -> Vec<[Vec<u32>; 2]> {
    real_book(
        include_str!("../../tests/fixtures/btcusdt_2026_12_16_depth.txt"),
        "0.001",
    )
}

/// The MT5 DOM of WINZ26, about ten levels a side, in lots.
fn mt5_win_books() -> Vec<[Vec<u32>; 2]> {
    real_book(
        include_str!("../../tests/fixtures/winz26_2026_12_15_mt5_depth.txt"),
        "1",
    )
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

/// Under the default profile each stretch of the ramp holds its share of
/// the book: about two thirds blue, a fifth green, a tenth yellow and
/// orange, and the white top for the largest few in a hundred and every
/// wall.
#[test]
fn each_stretch_of_the_ramp_holds_its_share_of_the_book() {
    let bids = deep_side(1, &[(140, 55), (700, 140), (1_500, 60)]);
    let asks = deep_side(2, &[(90, 90), (900, 300), (1_700, 200)]);
    let near: Vec<Decimal> = bids[..NEAR_LEVELS]
        .iter()
        .chain(&asks[..NEAR_LEVELS])
        .map(|size| Decimal::try_from(*size).unwrap())
        .collect();
    let deep = HeatScale::from_sample(near, DEFAULT).unwrap();
    let win_sides: [Vec<f64>; 2] =
        [&WIN_BIDS[..], &WIN_ASKS[..]].map(|side| side.iter().map(|s| f64::from(*s)).collect());
    for (book, scale, sides, tolerance) in [
        ("deep", deep, [&bids, &asks], 0.05),
        ("WIN", win_scale(), [&win_sides[0], &win_sides[1]], 0.08),
    ] {
        let bands: Vec<u32> = sides
            .iter()
            .flat_map(|side| side.iter())
            .map(|peak| scale.band(*peak))
            .collect();
        let shares = ramp_shares(&bands);
        for (share, target) in shares.iter().zip([0.65, 0.21, 0.12, 0.02]) {
            assert!((share - target).abs() <= tolerance, "{book}: {shares:.3?}");
        }
    }
    for wall in [55.0, 90.0, 300.0] {
        assert_eq!(deep.band(wall), 16, "{wall}");
    }
    assert_eq!(win_scale().band(1_213.0), 16);
}

/// Under the calm profile the book reads calm: most of it near the ground, the largest few lit
/// and the very largest white, measured on each book and read in rows of
/// one level and of six (a BTC tape row at the default zoom reads the
/// largest of about six). Each row of the table is a book and a row width
/// with its shares: near the ground, dim, lit and white.
#[test]
fn the_calm_profile_reads_calm_and_its_largest_levels_stand_out() {
    let bids = deep_side(1, &[(140, 55), (700, 140), (1_500, 60)]);
    let asks = deep_side(2, &[(90, 90), (900, 300), (1_700, 200)]);
    let thousandths = |side: &[f64]| -> Vec<u32> {
        side[..NEAR_LEVELS]
            .iter()
            .map(|size| (size * 1_000.0).ceil() as u32)
            .collect()
    };
    let deep = vec![[thousandths(&bids), thousandths(&asks)]];
    let win = vec![[WIN_BIDS.to_vec(), WIN_ASKS.to_vec()]];
    let (btc, mt5) = (btc_books(), mt5_win_books());
    for (book, books, row, expected) in [
        ("deep", &deep, 1, [0.90, 0.075, 0.025, 0.005]),
        ("WIN", &win, 1, [0.90, 0.075, 0.025, 0.005]),
        ("BTCUSDT", &btc, 1, [0.90, 0.075, 0.025, 0.005]),
        ("BTCUSDT", &btc, 6, [0.58, 0.29, 0.13, 0.02]),
        ("WINZ26 MT5", &mt5, 1, [0.90, 0.075, 0.025, 0.005]),
        ("WINZ26 MT5", &mt5, 2, [0.85, 0.1, 0.04, 0.01]),
    ] {
        let sample = books
            .iter()
            .flatten()
            .flatten()
            .map(|size| Decimal::from(*size));
        let scale = HeatScale::from_sample(sample.collect(), CALM).unwrap();
        let bands: Vec<u32> = books
            .iter()
            .flatten()
            .flat_map(|side| side.chunks(row))
            .map(|levels| scale.band(f64::from(*levels.iter().max().unwrap())))
            .collect();
        let shares = calm_shares(&bands);
        for (share, target) in shares.iter().zip(expected) {
            assert!(
                (share - target).abs() <= (target * 0.4).max(0.01),
                "{book} rows of {row}: {shares:.3?}, expected {expected:?}"
            );
        }
    }
    let deep = HeatScale::from_sample(
        deep[0]
            .iter()
            .flatten()
            .map(|size| Decimal::from(*size))
            .collect(),
        CALM,
    )
    .unwrap();
    for wall in [55_000, 90_000, 300_000] {
        assert_eq!(deep.band(f64::from(wall)), 16, "{wall}");
    }
    let win = HeatScale::from_sample(win_sample(), CALM).unwrap();
    assert_eq!(win.band(1_213.0), 16);
}

/// A larger level never reads cooler.
#[test]
fn a_larger_level_never_reads_cooler() {
    let scale = win_scale();
    let mut size = 10.0;
    let mut last = 1_u32;
    while size < 3_000.0 {
        let band = scale.band(size);
        assert!((1..=16).contains(&band) && band >= last, "{size}");
        last = band;
        size *= 1.03;
    }
    assert_eq!(last, 16);
    assert_eq!(scale.band(0.0), 1);
    assert_eq!(scale.band(f64::NAN), 1);
    assert_eq!(scale.intensity(430.0), 7.0 / 16.0);

    // A book of one size has no ranks to tell apart: it reads mid-ramp, and
    // only a level well over it is a wall.
    let flat = HeatScale::from_sample(vec![Decimal::from(400); 80], DEFAULT).unwrap();
    assert_eq!(flat.band(400.0), 7);
    assert_eq!(flat.band(700.0), 16);

    // Under the calm profile the median level reads at the ground, the
    // book's largest regular level lit, and a flat book stands nothing out.
    let calm = HeatScale::from_sample(win_sample(), CALM).unwrap();
    assert_eq!(calm.intensity(430.0), 1.0 / 16.0);
    assert!(calm.band(980.0) >= 6);
    let flat = HeatScale::from_sample(vec![Decimal::from(400); 80], CALM).unwrap();
    assert_eq!(flat.band(400.0), 1);
    assert_eq!(flat.band(700.0), 16);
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
        HeatScale::from_sample(sizes(&deep), DEFAULT),
        Some(near),
        "the far book must be able to move a whole-book scale"
    );
    assert_eq!(measured(deep), Some(near));
    for count in [WIN_BIDS.len(), NEAR_LEVELS] {
        let snapshot = deep_snapshot(count, 0, 0, 0);
        let whole = HeatScale::from_sample(sizes(&snapshot), DEFAULT);
        assert_eq!(measured(snapshot), whole, "{count} levels a side");
    }
}

/// A shallow book (MT5 sends about ten levels a side) whose biggest level
/// comes and goes each update must not move the scale: every band would
/// change colour at once and the book would blink.
#[test]
fn a_wall_that_comes_and_goes_does_not_move_the_scale() {
    for profile in [DEFAULT_HEAT_PROFILE, CALM_HEAT_PROFILE] {
        let history = blinking_wall(profile);
        let scales: Vec<_> = (0..6)
            .map(|update| history.heat_scale_at(SCALE_STEP_MS * update))
            .collect();
        assert!(
            scales.iter().all(|scale| *scale == scales[0]),
            "{profile:?}: {scales:?}"
        );
    }
}

/// A new profile reads the whole retained book in its own cuts at once:
/// every instant, past ones too, takes the scale measured in it.
#[test]
fn a_new_profile_reads_the_retained_book_in_its_own_cuts_at_once() {
    let mut history = win_history();
    assert_eq!(history.heat_scale_at(0).unwrap().ranks, DEFAULT);
    let calm = HeatmapConfig {
        heat_profile: CALM_HEAT_PROFILE,
        ..history.config.clone()
    };
    history.update_config(calm).unwrap();
    let scale = history.heat_scale_at(0).unwrap();
    assert_eq!(scale.ranks, CALM);
    assert_eq!(Some(scale), HeatScale::measure(&history));
}

/// Six updates of a shallow WIN book, its fourth bid a wall every other one.
fn blinking_wall(heat_profile: HeatProfile) -> LiquidityHistory {
    let mut history = LiquidityHistory::new(HeatmapConfig {
        enabled: true,
        price_grouping: Decimal::from(5),
        heat_profile,
        ..HeatmapConfig::default()
    });
    let bids = &WIN_BIDS[..10];
    let asks = &WIN_ASKS[..10];
    let mut walled_bids = bids.to_vec();
    walled_bids[3] = 5_000;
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
    }
    history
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

/// A cap that evicts the front of the history restarts every standing run
/// at its cutoff while a run that ended keeps its start: any instant before
/// the cutoff reads the scale in force at it, so both date alike, as
/// retention's cutoff already did.
#[test]
fn a_capped_history_reads_the_scale_at_its_cutoff_before_it() {
    let mut history = LiquidityHistory::new(HeatmapConfig {
        enabled: true,
        price_grouping: Decimal::from(5),
        max_history_runs: 1,
        ..HeatmapConfig::default()
    });
    history
        .install_snapshot(0, 1, win_snapshot(1, &WIN_BIDS, &WIN_ASKS))
        .unwrap();
    let late = SCALE_WINDOW_MS + SCALE_STEP_MS;
    let (bids, asks) = (scaled(&WIN_BIDS, 16), scaled(&WIN_ASKS, 16));
    history
        .install_snapshot(late, 2, win_snapshot(2, &bids, &asks))
        .unwrap();
    // The next book closes the second one's runs, past the cap.
    history
        .install_snapshot(late + 1, 3, win_snapshot(3, &bids, &asks))
        .unwrap();
    let cutoff = history
        .runs_evicted_through_ms()
        .expect("the cap evicted the second book's runs");
    assert_ne!(
        history.heat_scale_at(cutoff),
        Some(win_scale()),
        "a new scale is in force"
    );
    for before in [0, cutoff - 1] {
        assert_eq!(
            history.heat_scale_at(before),
            history.heat_scale_at(cutoff),
            "at {before}"
        );
    }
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
        HeatScale::pinned(Decimal::from(1000), pinned.gamma, DEFAULT)
    );
    pinned.intensity_mode = IntensityMode::BookScale;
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
        ranks: DEFAULT,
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

/// A row of many levels is ranked among rows of as many: the chance that
/// so many levels all sit at or under its largest. One level reads as
/// itself; a wide row needs a larger level for the same band; a wall still
/// reads the top.
#[test]
fn a_wide_row_is_ranked_among_rows_of_as_many_levels() {
    // A thousand sizes a twentieth apart, from one up.
    let size = |index: i32| 1.05_f64.powi(index);
    let sample = (0..1_000)
        .map(|index| Decimal::try_from(size(index)).unwrap())
        .collect();
    let scale = HeatScale::from_sample(sample, CALM).unwrap();
    for level in [size(0), size(600), size(950), size(995)] {
        assert_eq!(scale.row_band(level, 1), scale.band(level));
        assert!(scale.row_band(level, 50) <= scale.band(level), "{level}");
    }
    // The book's largest level is top-lit alone but, the largest of fifty,
    // no rarer than about a row in ten: dim.
    assert_eq!(scale.band(size(999)), 16);
    assert!(scale.row_band(size(999), 50) <= 2);
    let wall = 2f64.powf(f64::from(scale.wall) / 16.0) * 1.01;
    assert_eq!(scale.row_band(wall, 50), 16);
}

/// The log's revision moves exactly when a step comes or goes, so a band
/// coloured on it may be kept while the revision stands.
#[test]
fn the_revision_moves_only_when_a_step_comes_or_goes() {
    fn scale(maximum: i64) -> HeatScale {
        HeatScale::pinned(maximum.into(), 1.0, DEFAULT_HEAT_PROFILE.band_ranks).unwrap()
    }
    type Change = fn(&mut HeatScaleLog);
    let changes: [(&str, Change, bool); 6] = [
        ("the first step", |log| log.record(0, scale(100)), true),
        (
            "a scale inside the hysteresis",
            |log| log.record(SCALE_STEP_MS, scale(100)),
            false,
        ),
        (
            "a scale past it",
            |log| log.record(2 * SCALE_STEP_MS, scale(100_000)),
            true,
        ),
        (
            "a prune keeping every step",
            |log| log.prune(SCALE_STEP_MS),
            false,
        ),
        (
            "a prune dropping one",
            |log| log.prune(3 * SCALE_STEP_MS),
            true,
        ),
        ("a clear", HeatScaleLog::clear, true),
    ];
    let mut log = HeatScaleLog::default();
    for (case, change, moves) in changes {
        let before = log.revision();
        change(&mut log);
        assert_eq!(log.revision() != before, moves, "{case}");
    }
}
