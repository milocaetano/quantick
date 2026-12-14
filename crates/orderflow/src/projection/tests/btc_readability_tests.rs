//! A deep BTC-like book stays readable: quiet levels sit low on the ramp but
//! apart from the canvas, the median reads above them, walls stand out, and
//! the presence floor is not a carpet.
//!
//! Regression for a scale measured on the whole book: 1,850 levels a side of
//! far dust pulled the quiet anchor down and painted the whole visible book
//! loud (p10 against the canvas 55), and the earlier presence floor painted
//! 43% of the visible bands at one colour (median against p10 1.8).

use super::heat_colour_tests::{DARK_CANVAS, cie76, dark_style, over};
use super::*;
use crate::config::theme::{PRESENCE_INTENSITY, heat_fill_parts};
use crate::config::{DisplayGrouping, IntensityMode};

/// A seeded generator, so the fixture is the same book on every run.
struct Lcg(u64);

impl Lcg {
    fn unit(&mut self) -> f64 {
        self.0 = self
            .0
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        ((self.0 >> 11) as f64) / ((1_u64 << 53) as f64)
    }

    fn log_between(&mut self, low: f64, high: f64) -> f64 {
        (low.ln() + (high.ln() - low.ln()) * self.unit()).exp()
    }
}

/// Levels a side, half a dollar apart.
const LEVELS: usize = 1_850;
/// The best bid, in half dollars: 100,000.0.
const TOUCH: i64 = 200_000;
const BAR_MS: i64 = 30_000;
const BARS: i64 = 12;

/// Size at `d` levels from the touch, at `half` (the price in half dollars):
/// a few coins near the touch, tenths out to $100, dust beyond, and
/// round-number walls every $10 (near), $50, $100 and $500.
fn btc_size(rng: &mut Lcg, d: usize, half: i64) -> Decimal {
    let base = if d < 20 {
        rng.log_between(0.8, 6.0)
    } else if d < 200 {
        rng.log_between(0.1, 2.0)
    } else {
        rng.log_between(0.002, 0.2)
    };
    let wall = if half % 1_000 == 0 {
        rng.log_between(60.0, 150.0)
    } else if half % 200 == 0 {
        rng.log_between(15.0, 40.0)
    } else if half % 100 == 0 {
        rng.log_between(4.0, 10.0)
    } else if half % 20 == 0 && d < 400 {
        rng.log_between(1.5, 3.0)
    } else {
        0.0
    };
    Decimal::new((((base + wall) * 1_000.0).round() as i64).max(1), 3)
}

fn half(level: i64) -> Decimal {
    Decimal::new(5, 1) * Decimal::from(level)
}

fn levels(rng: &mut Lcg, bid: bool, count: usize) -> Vec<BookLevel> {
    (0..count)
        .map(|d| {
            let at = if bid {
                TOUCH - d as i64
            } else {
                TOUCH + 1 + d as i64
            };
            BookLevel::new(half(at), btc_size(rng, d, at)).unwrap()
        })
        .collect()
}

/// Six minutes of a deep book whose near 200 levels breathe every 30 s.
fn btc_tape() -> (LiquidityHistory, Vec<Bar>) {
    let mut history = LiquidityHistory::new(HeatmapConfig {
        enabled: true,
        price_grouping: dec("0.5"),
        display_grouping: DisplayGrouping::Adaptive { target_rows: 128 },
        gamma: 1.8,
        opacity: 0.9,
        intensity_mode: IntensityMode::VisibleP99,
        ..HeatmapConfig::default()
    });
    let mut rng = Lcg(0x5EED_1234);
    let (bids, asks) = (
        levels(&mut rng, true, LEVELS),
        levels(&mut rng, false, LEVELS),
    );
    history
        .install_snapshot(0, 1, BookSnapshot::new(1, bids, asks, BookCoverage::Full))
        .unwrap();
    for i in 1..BARS as u64 {
        let (bids, asks) = (levels(&mut rng, true, 200), levels(&mut rng, false, 200));
        history
            .apply_delta(i as i64 * BAR_MS, &BookDelta::new(i + 1, i + 1, bids, asks))
            .unwrap();
    }
    history
        .apply_delta(
            BARS * BAR_MS - 1,
            &BookDelta::new(BARS as u64 + 1, BARS as u64 + 1, vec![], vec![]),
        )
        .unwrap();
    let bars = (0..BARS)
        .map(|i| Bar {
            open: half(TOUCH),
            high: half(TOUCH + 2),
            low: half(TOUCH - 2),
            close: half(TOUCH),
            ..bar(i * BAR_MS, i * BAR_MS + BAR_MS - 1)
        })
        .collect();
    (history, bars)
}

#[test]
fn a_deep_btc_book_stays_readable() {
    let (history, bars) = btc_tape();
    let timeline = BarTimeline::from_bars(0, &bars, None, None);
    let prices = PriceWindow::new(dec("99900"), dec("100100")).unwrap();
    let settled = project_settled(&history, &timeline, prices, None);
    let cells = &settled.cells;
    assert!(cells.len() > 1_000, "{}", cells.len());

    let style = dark_style();
    let canvas = DARK_CANVAS.map(f32::from);
    let painted = |cell: &HeatmapCell| {
        let (rgb, alpha) = heat_fill_parts(&style, cell.side, cell.intensity, cell.alpha)
            .unwrap_or_else(|| panic!("unpainted {cell:?}"));
        over(rgb, alpha, DARK_CANVAS)
    };
    let newest = cells.iter().map(|cell| cell.x1).fold(f64::MIN, f64::max);
    let mut column: Vec<&HeatmapCell> = cells
        .iter()
        .filter(|cell| cell.x1 >= newest - 1e-9)
        .collect();
    column.sort_by_key(|cell| cell.quantity);
    let at = |share: f64| painted(column[(share * column.len() as f64) as usize]);
    let (p10, p50, p90) = (at(0.10), at(0.50), at(0.90));
    let wall = painted(column[column.len() - 1]);

    let quiet = cie76(p10, canvas);
    let median = cie76(p50, p10);
    let upper = cie76(p90, p50);
    let walls = cie76(wall, p50);
    let floor = cells
        .iter()
        .filter(|cell| cell.intensity <= PRESENCE_INTENSITY)
        .count() as f64
        / cells.len() as f64;
    let metrics = format!(
        "p10/canvas {quiet:.1}, p50/p10 {median:.1}, p90/p50 {upper:.1}, \
         wall/p50 {walls:.1}, floor {floor:.3}"
    );
    // Quiet levels are present but low; loud only when the scale is wrong.
    assert!((10.0..=40.0).contains(&quiet), "{metrics}");
    assert!(median >= 20.0, "{metrics}");
    assert!(upper >= 30.0, "{metrics}");
    assert!(walls >= 50.0, "{metrics}");
    assert!(floor <= 0.15, "{metrics}");
}
