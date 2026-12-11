//! A level's heat colour is a pure function of its resting size per base
//! level, the book's scale and the look: zoom, pan, display grouping and the
//! cell cap never recolour it, and resting size is always painted.

use std::collections::{BTreeMap, BTreeSet};

use super::*;
use crate::config::IntensityMode;
use crate::config::theme::PaletteChoice;
use crate::config::theme::{OrderflowRenderStyle, PRESENCE_ALPHA, heat_fill_parts};
use crate::projection::heat_scale::tests::{WIN_ASKS, WIN_BIDS, win_snapshot};

pub(super) const DARK_CANVAS: [u8; 3] = [0x13, 0x17, 0x22];
const SLATE_CANVAS: [u8; 3] = [0x25, 0x2F, 0x37];

fn heat_config(display_grouping: DisplayGrouping) -> HeatmapConfig {
    HeatmapConfig {
        enabled: true,
        price_grouping: dec("5"),
        display_grouping,
        ..HeatmapConfig::default()
    }
}

/// One standing book from the start of the chart to its end.
fn standing(config: HeatmapConfig, bids: &[u32], asks: &[u32]) -> LiquidityHistory {
    let mut history = LiquidityHistory::new(config);
    history
        .install_snapshot(0, 1, win_snapshot(1, bids, asks))
        .unwrap();
    history
        .apply_delta(3_900, &BookDelta::new(2, 2, vec![], vec![]))
        .unwrap();
    history
}

fn bars() -> Vec<Bar> {
    (0..4).map(|i| bar(i * 1_000, i * 1_000 + 999)).collect()
}

/// The whole chart, and its newest half.
fn time_windows() -> [BarTimeline; 2] {
    let closed = bars();
    [
        BarTimeline::from_bars(0, &closed, None, None),
        BarTimeline::from_bars(2, &closed[2..], None, None),
    ]
}

fn window(low: i64, high: i64) -> PriceWindow {
    PriceWindow::new(Decimal::from(low), Decimal::from(high)).unwrap()
}

pub(super) fn dark_style() -> OrderflowRenderStyle {
    let mut style = OrderflowRenderStyle::default();
    style.resolve_palette(
        PaletteChoice::Inherited,
        &quantick_appearance::ResolvedTheme::bundled_dark().orderflow,
    );
    style
}

fn fill(style: &OrderflowRenderStyle, cell: &HeatmapCell) -> Option<([u8; 3], f32)> {
    heat_fill_parts(style, cell.side, cell.intensity, cell.alpha)
}

/// CIE76 distance between two sRGB colours (D65).
pub(super) fn cie76(a: [f32; 3], b: [f32; 3]) -> f32 {
    fn lab(rgb: [f32; 3]) -> [f32; 3] {
        let [r, g, b] = rgb.map(|channel| {
            let c = channel / 255.0;
            if c <= 0.04045 {
                c / 12.92
            } else {
                ((c + 0.055) / 1.055).powf(2.4)
            }
        });
        let x = (0.4124 * r + 0.3576 * g + 0.1805 * b) / 0.95047;
        let y = 0.2126 * r + 0.7152 * g + 0.0722 * b;
        let z = (0.0193 * r + 0.1192 * g + 0.9505 * b) / 1.08883;
        let f = |t: f32| {
            if t > 216.0 / 24_389.0 {
                t.cbrt()
            } else {
                (24_389.0 / 27.0 * t + 16.0) / 116.0
            }
        };
        let (fx, fy, fz) = (f(x), f(y), f(z));
        [116.0 * fy - 16.0, 500.0 * (fx - fy), 200.0 * (fy - fz)]
    }
    let (a, b) = (lab(a), lab(b));
    ((a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2) + (a[2] - b[2]).powi(2)).sqrt()
}

pub(super) fn over(rgb: [u8; 3], alpha: f32, canvas: [u8; 3]) -> [f32; 3] {
    [0, 1, 2].map(|i| f32::from(rgb[i]) * alpha + f32::from(canvas[i]) * (1.0 - alpha))
}

/// Every resting cell paints, visibly apart from an empty level on both dark
/// canvases.
fn assert_present(cells: &[HeatmapCell]) {
    let style = dark_style();
    for cell in cells.iter().filter(|cell| cell.quantity > Decimal::ZERO) {
        let (rgb, alpha) = fill(&style, cell).unwrap_or_else(|| panic!("unpainted {cell:?}"));
        for canvas in [DARK_CANVAS, SLATE_CANVAS] {
            let canvas_f = canvas.map(f32::from);
            let distance = cie76(over(rgb, alpha, canvas), canvas_f);
            assert!(distance >= 10.0, "{distance} for {cell:?} on {canvas:?}");
        }
    }
}

type Colour = (u32, Option<([u8; 3], u32)>);

fn colours(cells: &[HeatmapCell]) -> BTreeMap<(bool, Decimal), Colour> {
    let style = dark_style();
    let mut colours = BTreeMap::new();
    for cell in cells {
        let colour = (
            cell.intensity.to_bits(),
            fill(&style, cell).map(|(rgb, alpha)| (rgb, alpha.to_bits())),
        );
        let previous = colours.insert((cell.side == BookSide::Bid, cell.price_bucket), colour);
        assert!(previous.is_none_or(|previous| previous == colour));
    }
    colours
}

#[test]
fn colour_of_a_level_is_identical_across_zoom_and_pan() {
    let history = standing(heat_config(DisplayGrouping::Native), &WIN_BIDS, &WIN_ASKS);
    let mut seen: BTreeMap<(bool, Decimal), Colour> = BTreeMap::new();
    let mut scales = BTreeSet::new();
    let mut projections = 0;
    for timeline in time_windows() {
        // The whole book, +-30 levels, +-8 levels, and panned to the bids.
        for prices in [
            window(99_600, 100_400),
            window(99_850, 100_150),
            window(99_955, 100_045),
            window(99_700, 99_990),
        ] {
            let settled = project_settled(&history, &timeline, prices, None);
            assert!(!settled.cells.is_empty());
            scales.insert(format!("{:?}", settled.heat_scale));
            assert_present(&settled.cells);
            for (level, colour) in colours(&settled.cells) {
                let first = *seen.entry(level).or_insert(colour);
                assert_eq!(first, colour, "{level:?} recoloured by the window");
            }
            projections += 1;
        }
    }
    assert_eq!(projections, 8);
    assert_eq!(seen.len(), WIN_BIDS.len() + WIN_ASKS.len());
    assert_eq!(
        scales.into_iter().collect::<Vec<_>>(),
        [format!(
            "{:?}",
            Some(HeatScale {
                floor_q: 32,
                full_q: 40
            })
        )]
    );
}

fn grouped(history: &mut LiquidityHistory, grouping: DisplayGrouping) {
    history.update_config(heat_config(grouping)).unwrap();
}

#[test]
fn grouped_cells_colour_by_size_per_level() {
    // A uniform book, whole buckets at every multiple: one colour throughout.
    let uniform = [400_u32; 40];
    let mut history = standing(heat_config(DisplayGrouping::Native), &uniform, &uniform);
    let timeline = BarTimeline::from_bars(0, &bars(), None, None);
    let mut intensities = BTreeSet::new();
    let mut multiples = BTreeSet::new();
    for (grouping, prices) in [
        (DisplayGrouping::Native, window(99_700, 100_300)),
        (DisplayGrouping::Multiple(2), window(99_700, 100_300)),
        (DisplayGrouping::Multiple(5), window(99_700, 100_300)),
        (DisplayGrouping::Multiple(10), window(99_700, 100_300)),
        (
            DisplayGrouping::Adaptive { target_rows: 24 },
            window(99_700, 100_300),
        ),
        (
            DisplayGrouping::Adaptive { target_rows: 24 },
            window(99_400, 100_600),
        ),
    ] {
        grouped(&mut history, grouping);
        let settled = project_settled(&history, &timeline, prices, None);
        multiples.insert(settled.effective_grouping.multiple);
        assert_present(&settled.cells);
        intensities.extend(settled.cells.iter().map(|cell| cell.intensity.to_bits()));
    }
    assert_eq!(
        multiples.into_iter().collect::<Vec<_>>(),
        [1, 2, 5, 10],
        "the adaptive zooms resolve to two different multiples"
    );
    assert_eq!(intensities.len(), 1, "{intensities:?}");

    // The real book: a band reads the average size per level of its range,
    // and its quantity stays the honest sum.
    let mut history = standing(heat_config(DisplayGrouping::Native), &WIN_BIDS, &WIN_ASKS);
    let wall_price = Decimal::from(super::super::heat_scale::tests::WIN_TOUCH - 5 * 33);
    for multiple in [1_u32, 2, 5] {
        grouped(&mut history, DisplayGrouping::Multiple(multiple));
        let settled = project_settled(&history, &timeline, window(99_600, 100_400), None);
        assert_present(&settled.cells);
        let bids: Vec<&HeatmapCell> = settled
            .cells
            .iter()
            .filter(|cell| cell.side == BookSide::Bid)
            .collect();
        let wall = bids
            .iter()
            .find(|cell| {
                (cell.price_bucket..cell.price_bucket + Decimal::from(5 * multiple))
                    .contains(&wall_price)
            })
            .unwrap();
        let members: u32 = WIN_BIDS
            .iter()
            .enumerate()
            .filter(|(index, _)| {
                let price = Decimal::from(super::super::heat_scale::tests::WIN_TOUCH)
                    - Decimal::from(5 * *index as i64);
                (wall.price_bucket..wall.price_bucket + Decimal::from(5 * multiple))
                    .contains(&price)
            })
            .map(|(_, size)| *size)
            .sum();
        assert_eq!(wall.quantity, Decimal::from(members));
        if multiple == 1 {
            assert!(
                bids.iter()
                    .all(|cell| cell.price_bucket == wall_price || cell.intensity < wall.intensity)
            );
        }
        // A larger average per level never reads quieter.
        for a in &bids {
            for b in &bids {
                if a.quantity < b.quantity {
                    assert!(a.intensity <= b.intensity, "{a:?} over {b:?}");
                }
            }
        }
    }
}

#[test]
fn resting_size_is_always_painted() {
    // A one-lot level beside a 100,000-lot wall, and an empty level between.
    let mut config = heat_config(DisplayGrouping::Native);
    config.intensity_mode = IntensityMode::VisibleP99;
    let mut history = LiquidityHistory::new(config);
    history
        .install_snapshot(
            0,
            1,
            BookSnapshot::new(
                1,
                vec![level("99995", "1"), level("99990", "100000")],
                vec![level("100010", "1")],
                BookCoverage::Full,
            ),
        )
        .unwrap();
    history
        .apply_delta(3_900, &BookDelta::new(2, 2, vec![], vec![]))
        .unwrap();
    let timeline = BarTimeline::from_bars(0, &bars(), None, None);
    let settled = project_settled(&history, &timeline, window(99_900, 100_100), None);
    assert_present(&settled.cells);
    let levels: BTreeSet<_> = colours(&settled.cells).into_keys().collect();
    assert_eq!(
        levels,
        BTreeSet::from([
            (true, dec("99990")),
            (true, dec("99995")),
            (false, dec("100010"))
        ]),
        "an empty level yields no cell"
    );

    // The lit pane paints every resting cell too, at least at the floor.
    let light = quantick_appearance::ResolvedTheme::parse(quantick_appearance::LIGHT).unwrap();
    let mut lit = OrderflowRenderStyle::default();
    lit.resolve_palette(
        PaletteChoice::Inherited,
        &light
            .surface(quantick_appearance::ChartSurface::LitFlow)
            .orderflow,
    );
    let opacity = heat_config(DisplayGrouping::Native).opacity;
    for cell in settled.cells.iter() {
        let (_, alpha) = fill(&lit, cell).unwrap();
        assert!(
            alpha >= PRESENCE_ALPHA * opacity - 1e-6,
            "{alpha} for {cell:?}"
        );
    }
}

#[test]
fn the_cap_is_not_the_scale() {
    let mut history = standing(heat_config(DisplayGrouping::Native), &WIN_BIDS, &WIN_ASKS);
    let timeline = BarTimeline::from_bars(0, &bars(), None, None);
    let prices = window(99_600, 100_400);
    let free = project_settled(&history, &timeline, prices, None);
    history
        .update_config(HeatmapConfig {
            max_visible_cells: 20,
            ..heat_config(DisplayGrouping::Native)
        })
        .unwrap();
    let capped = project_settled(&history, &timeline, prices, None);
    assert_eq!(capped.cells.len(), 20);
    assert_eq!(capped.dropped_cells, free.cells.len() - 20);
    assert_eq!(capped.heat_scale, free.heat_scale);
    let free = colours(&free.cells);
    for (level, colour) in colours(&capped.cells) {
        assert_eq!(free[&level].0, colour.0, "{level:?}");
    }
}

#[test]
fn the_same_history_colours_the_same() {
    let history = standing(heat_config(DisplayGrouping::Native), &WIN_BIDS, &WIN_ASKS);
    let timeline = BarTimeline::from_bars(0, &bars(), None, None);
    let prices = window(99_850, 100_150);
    let first = project_settled(&history, &timeline, prices, None);
    let second = project_settled(&history, &timeline, prices, None);
    assert!(first.heat_scale.is_some());
    assert_eq!(first, second);
}
