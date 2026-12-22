//! A level's heat colour is a pure function of its resting size per base
//! level, the book's scale and the look: zoom, pan, display grouping and the
//! cell cap never recolour it, and resting size is always painted.

use std::collections::{BTreeMap, BTreeSet};

use rust_decimal::prelude::ToPrimitive as _;

use super::*;
use crate::config::IntensityMode;
use crate::config::theme::PaletteChoice;
use crate::config::theme::{OrderflowRenderStyle, PRESENCE_ALPHA, heat_fill_parts};
use crate::history::fixtures::{WIN_ASKS, WIN_BIDS, WIN_TOUCH, btc_books, win_snapshot};

/// In the colourful profile, whose rows read their largest level alone.
fn heat_config(display_grouping: DisplayGrouping) -> HeatmapConfig {
    HeatmapConfig {
        heat_profile: crate::heat_profile::COLOURFUL_HEAT_PROFILE,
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

/// Every resting cell paints: resting size is never quantized away. How far
/// it reads from the canvas is the theme's ramp, which the trader picks.
fn assert_present(cells: &[HeatmapCell]) {
    let style = dark_style();
    for cell in cells.iter().filter(|cell| cell.quantity > Decimal::ZERO) {
        let (_, alpha) = fill(&style, cell).unwrap_or_else(|| panic!("unpainted {cell:?}"));
        assert!(alpha > 0.0, "transparent {cell:?}");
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
            assert!(!settled.bands().is_empty());
            scales.insert(format!("{:?}", settled.heat_scale));
            assert_present(&settled.bands());
            for (level, colour) in colours(&settled.bands()) {
                let first = *seen.entry(level).or_insert(colour);
                assert_eq!(first, colour, "{level:?} recoloured by the window");
            }
            projections += 1;
        }
    }
    assert_eq!(projections, 8);
    assert_eq!(seen.len(), WIN_BIDS.len() + WIN_ASKS.len());
    assert_eq!(scales.len(), 1, "{scales:?}");
}

fn grouped(history: &mut LiquidityHistory, grouping: DisplayGrouping) {
    history.update_config(heat_config(grouping)).unwrap();
}

#[test]
fn grouped_cells_colour_by_their_largest_level() {
    // A uniform book, whole buckets at every multiple: one colour at each
    // grouping, and never a warmer one in a wider band.
    let uniform = [400_u32; 40];
    let mut history = standing(heat_config(DisplayGrouping::Native), &uniform, &uniform);
    let timeline = BarTimeline::from_bars(0, &bars(), None, None);
    let mut read: BTreeMap<u32, f32> = BTreeMap::new();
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
        assert_present(&settled.bands());
        let intensities: BTreeSet<u32> = settled
            .bands()
            .iter()
            .map(|cell| cell.intensity.to_bits())
            .collect();
        assert_eq!(intensities.len(), 1, "{grouping:?}: {intensities:?}");
        let multiple = settled.effective_grouping.multiple;
        let intensity = settled.bands()[0].intensity;
        assert_eq!(*read.entry(multiple).or_insert(intensity), intensity);
    }
    assert_eq!(
        read.keys().copied().collect::<Vec<_>>(),
        [1, 2, 5, 10],
        "the adaptive zooms resolve to two different multiples"
    );
    let by_width: Vec<f32> = read.into_values().collect();
    assert!(
        by_width.windows(2).all(|pair| pair[1] <= pair[0]),
        "{by_width:?}"
    );

    // The real book: a band reads its largest level, and its quantity stays
    // the honest sum.
    let mut history = standing(heat_config(DisplayGrouping::Native), &WIN_BIDS, &WIN_ASKS);
    let wall_price = Decimal::from(WIN_TOUCH - 5 * 33);
    for multiple in [1_u32, 2, 5] {
        grouped(&mut history, DisplayGrouping::Multiple(multiple));
        let settled = project_settled(&history, &timeline, window(99_600, 100_400), None);
        assert_present(&settled.bands());
        let bands = settled.bands();
        let bids: Vec<&HeatmapCell> = bands
            .iter()
            .filter(|cell| cell.side == BookSide::Bid)
            .collect();
        let members = |cell: &HeatmapCell| -> Vec<u32> {
            let range = cell.price_bucket..cell.price_bucket + Decimal::from(5 * multiple);
            WIN_BIDS
                .iter()
                .enumerate()
                .filter(|(index, _)| {
                    let price = Decimal::from(WIN_TOUCH) - Decimal::from(5 * *index as i64);
                    range.contains(&price)
                })
                .map(|(_, size)| *size)
                .collect()
        };
        let wall = bids
            .iter()
            .find(|cell| {
                (cell.price_bucket..cell.price_bucket + Decimal::from(5 * multiple))
                    .contains(&wall_price)
            })
            .unwrap();
        assert_eq!(
            wall.quantity,
            Decimal::from(members(wall).iter().sum::<u32>())
        );
        assert!(
            bids.iter()
                .all(|cell| cell.price_bucket == wall.price_bucket
                    || cell.intensity <= wall.intensity),
            "no band outshines the wall's at multiple {multiple}"
        );
        // A larger largest level never reads quieter.
        let peak = |cell: &HeatmapCell| members(cell).into_iter().max().unwrap_or(0);
        for a in &bids {
            for b in &bids {
                if peak(a) < peak(b) {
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
    config.intensity_mode = IntensityMode::BookScale;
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
    assert_present(&settled.bands());
    let levels: BTreeSet<_> = colours(&settled.bands()).into_keys().collect();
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
    for cell in settled.bands().iter() {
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
    let held = |settled: &SettledProjection| settled.heat_cells().count();
    assert!(held(&capped) <= 20, "{} bands", held(&capped));
    assert_eq!(capped.dropped_cells, held(&free) - held(&capped));
    assert_eq!(capped.heat_scale, free.heat_scale);
    let free = colours(&free.bands());
    for (level, colour) in colours(&capped.bands()) {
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

/// A level's painted colour and where its band begins, per level.
fn painted(cells: &[HeatmapCell]) -> BTreeMap<(bool, Decimal, u64), Colour> {
    let style = dark_style();
    cells
        .iter()
        .map(|cell| {
            let colour = (
                cell.intensity.to_bits(),
                fill(&style, cell).map(|(rgb, alpha)| (rgb, alpha.to_bits())),
            );
            (
                (
                    cell.side == BookSide::Bid,
                    cell.price_bucket,
                    cell.x0.to_bits(),
                ),
                colour,
            )
        })
        .collect()
}

/// Forty seconds on, twenty bid levels (20 to 39 from the touch) hold
/// sixteen times their size, and the book stands to 79 s.
fn raise_walls(history: &mut LiquidityHistory) {
    let walls: Vec<BookLevel> = (20..40)
        .map(|index| {
            BookLevel::new(
                Decimal::from(WIN_TOUCH - 5 * index as i64),
                Decimal::from(WIN_BIDS[index] * 16),
            )
            .unwrap()
        })
        .collect();
    history
        .apply_delta(40_000, &BookDelta::new(3, 3, walls, vec![]))
        .unwrap();
    history
        .apply_delta(79_000, &BookDelta::new(4, 4, vec![], vec![]))
        .unwrap();
}

/// Heat already painted keeps its colour when a later book moves the scale:
/// a band reads the scale in force when it began, on the whole chart and on
/// a window that begins after the scale moved.
#[test]
fn a_later_wall_does_not_recolour_the_past() {
    let mut history = standing(heat_config(DisplayGrouping::Native), &WIN_BIDS, &WIN_ASKS);
    let closed: Vec<Bar> = (0..8)
        .map(|i| bar(i * 10_000, i * 10_000 + 9_999))
        .collect();
    let timeline = BarTimeline::from_bars(0, &closed, None, None);
    let prices = window(99_600, 100_400);
    let before = project_settled(&history, &timeline, prices, None);
    let before_scale = before.heat_scale.unwrap();
    let was = painted(&before.bands());
    assert_eq!(was.len(), WIN_BIDS.len() + WIN_ASKS.len());

    raise_walls(&mut history);
    let after = project_settled(&history, &timeline, prices, None);
    let after_scale = after.heat_scale.unwrap();
    assert!(
        after_scale.cuts[14] >= before_scale.cuts[14] + 32,
        "the walls must move the scale: {before_scale:?} to {after_scale:?}"
    );
    assert_eq!(history.heat_scale_at(39_999), Some(before_scale));
    let now = painted(&after.bands());
    for (band, colour) in &was {
        assert_eq!(now.get(band), Some(colour), "{band:?} was recoloured");
    }
    // What began after the scale moved reads the new one.
    let bands = after.bands();
    let fresh: Vec<&HeatmapCell> = bands.iter().filter(|cell| cell.x0 > 0.0).collect();
    assert_eq!(fresh.len(), 20);
    for cell in fresh {
        let peak = cell.quantity.to_f64().unwrap();
        assert_eq!(cell.intensity, after_scale.intensity(peak), "{cell:?}");
    }

    // A window opening after the move clips the levels that only rested:
    // they keep the colour they began with.
    let late = BarTimeline::from_bars(5, &closed[5..], None, None);
    let clipped = project_settled(&history, &late, prices, None);
    let mut rested = 0;
    for cell in clipped.bands().iter() {
        let level = (cell.side == BookSide::Bid, cell.price_bucket);
        let walled = cell.side == BookSide::Bid
            && (20..40).any(|index| cell.price_bucket == Decimal::from(WIN_TOUCH - 5 * index));
        if !walled {
            let began = was[&(level.0, level.1, 0.0_f64.to_bits())];
            assert_eq!(cell.intensity.to_bits(), began.0, "{level:?} recoloured");
            rested += 1;
        }
    }
    assert_eq!(rested, WIN_BIDS.len() + WIN_ASKS.len() - 20);
}

/// Zoom never recolours a level: wherever adaptive grouping merges rows, a
/// band reads its largest level as that level reads at native rows, dated
/// by that level's own run, so a price and time read the same at every
/// zoom. Rows are a book: one standing since the start, and one whose walls
/// rose after the scale was first measured (levels of two dates).
#[test]
fn zoom_never_recolours_a_level_under_adaptive_grouping() {
    let closed: Vec<Bar> = (0..8)
        .map(|i| bar(i * 10_000, i * 10_000 + 9_999))
        .collect();
    let mut walled = standing(heat_config(DisplayGrouping::Native), &WIN_BIDS, &WIN_ASKS);
    raise_walls(&mut walled);
    for (book, mut history, late) in [
        (
            "standing",
            standing(heat_config(DisplayGrouping::Native), &WIN_BIDS, &WIN_ASKS),
            BarTimeline::from_bars(0, &bars(), None, None),
        ),
        (
            "walled",
            walled,
            BarTimeline::from_bars(5, &closed[5..], None, None),
        ),
    ] {
        let native = project_settled(&history, &late, window(99_600, 100_400), None);
        let native: BTreeMap<(bool, Decimal), (Decimal, u32)> = native
            .bands()
            .iter()
            .map(|cell| {
                let level = (cell.side == BookSide::Bid, cell.price_bucket);
                (level, (cell.quantity, cell.intensity.to_bits()))
            })
            .collect();
        assert_eq!(native.len(), WIN_BIDS.len() + WIN_ASKS.len(), "{book}");
        grouped(&mut history, DisplayGrouping::Adaptive { target_rows: 24 });
        let mut multiples = BTreeSet::new();
        for prices in [
            window(99_600, 100_400),
            window(99_850, 100_150),
            window(99_700, 99_990),
            window(99_955, 100_045),
        ] {
            let settled = project_settled(&history, &late, prices, None);
            let width = settled.effective_grouping.bucket_width;
            multiples.insert(settled.effective_grouping.multiple);
            assert!(!settled.bands().is_empty(), "{book} {prices:?}");
            for cell in settled.bands().iter() {
                let bid = cell.side == BookSide::Bid;
                let (_, largest) = native
                    .range((bid, cell.price_bucket)..(bid, cell.price_bucket + width))
                    .map(|(_, level)| *level)
                    .max()
                    .unwrap_or_else(|| panic!("{book}: no level under {cell:?}"));
                assert_eq!(
                    cell.intensity.to_bits(),
                    largest,
                    "{book} {prices:?}: {cell:?} does not read its largest level"
                );
            }
        }
        assert!(
            multiples.len() >= 3,
            "{book}: the zooms regroup: {multiples:?}"
        );
    }
}

/// The calm profile keeps a real deep book calm at every zoom: on the
/// BTCUSDT fixture's book (200 levels a side, sizes in thousandths of a
/// coin) the book's largest levels are lit while most of it is not, and a
/// grouped row reads its largest level ranked among rows of as many levels
/// ([`HeatScale::row_band`]), so wide rows do not all climb to the top.
#[test]
fn a_real_deep_book_reads_calm_at_every_zoom() {
    let [bids, asks] = btc_books().swap_remove(0);
    let config = HeatmapConfig {
        heat_profile: crate::heat_profile::BLUISH_HEAT_PROFILE,
        ..heat_config(DisplayGrouping::Native)
    };
    let mut history = standing(config.clone(), &bids, &asks);
    let timeline = BarTimeline::from_bars(0, &bars(), None, None);
    let whole = window(99_000, 101_000);
    let settled = project_settled(&history, &timeline, whole, None);
    let scale = settled.heat_scale.unwrap();
    let native: BTreeMap<(bool, Decimal), Decimal> = settled
        .bands()
        .iter()
        .map(|cell| {
            (
                (cell.side == BookSide::Bid, cell.price_bucket),
                cell.quantity,
            )
        })
        .collect();
    assert_eq!(native.len(), bids.len() + asks.len());
    let lit = settled
        .bands()
        .iter()
        .filter(|cell| scale.band(cell.quantity.to_f64().unwrap()) >= 6)
        .count();
    assert!((1..=native.len() / 10).contains(&lit), "{lit} lit");

    history
        .update_config(HeatmapConfig {
            display_grouping: DisplayGrouping::Adaptive { target_rows: 24 },
            ..config
        })
        .unwrap();
    let mut multiples = BTreeSet::new();
    for prices in [
        whole,
        window(99_850, 100_150),
        window(99_955, 100_045),
        window(99_200, 99_990),
    ] {
        let settled = project_settled(&history, &timeline, prices, None);
        let grouping = settled.effective_grouping;
        multiples.insert(grouping.multiple);
        assert!(!settled.bands().is_empty(), "{prices:?}");
        let mut lit = 0;
        for cell in settled.bands().iter() {
            let bid = cell.side == BookSide::Bid;
            let largest = native
                .range((bid, cell.price_bucket)..(bid, cell.price_bucket + grouping.bucket_width))
                .map(|(_, quantity)| *quantity)
                .max()
                .unwrap_or_else(|| panic!("no level under {cell:?}"));
            let peak = largest.to_f64().unwrap();
            assert_eq!(
                cell.intensity.to_bits(),
                scale.row_intensity(peak, grouping.multiple).to_bits(),
                "{prices:?}: {cell:?}"
            );
            lit += usize::from(scale.row_band(peak, grouping.multiple) >= 6);
        }
        let rows = settled.bands().len();
        assert!(lit * 4 <= rows, "{prices:?}: {lit} of {rows} rows lit");
    }
    assert!(multiples.len() >= 3, "the zooms regroup: {multiples:?}");
}

/// A book that keeps changing for two minutes: every half second one of
/// sixty bid levels and one ask level take a new size, so the scale steps
/// and bands begin and end all over the chart.
fn breathing(config: HeatmapConfig) -> LiquidityHistory {
    let mut history = LiquidityHistory::new(config);
    history
        .install_snapshot(0, 1, win_snapshot(1, &WIN_BIDS, &WIN_ASKS))
        .unwrap();
    for step in 1..240_u64 {
        let index = (step * 7 % 60) as i64;
        let size = Decimal::from(WIN_BIDS[index as usize] * (1 + (step % 5) as u32 * 3));
        let bid = BookLevel::new(Decimal::from(WIN_TOUCH - 5 * index), size).unwrap();
        let ask = BookLevel::new(
            Decimal::from(WIN_TOUCH + 5 + 5 * index),
            Decimal::from(WIN_ASKS[index as usize] * (1 + (step % 3) as u32 * 5)),
        )
        .unwrap();
        history
            .apply_delta(
                step as i64 * 500,
                &BookDelta::new(step + 1, step + 1, vec![bid], vec![ask]),
            )
            .unwrap();
    }
    history
}

/// Each band's colour keyed by what no pan moves: side, bucket,
/// generation and size. A key two bands share is left out.
pub(crate) fn colour_by_band(
    cells: &[HeatmapCell],
) -> BTreeMap<(bool, Decimal, u64, Decimal), (u32, u32)> {
    let mut seen: BTreeMap<_, Option<(u32, u32)>> = BTreeMap::new();
    for cell in cells {
        let key = (
            cell.side == BookSide::Bid,
            cell.price_bucket,
            cell.generation,
            cell.quantity,
        );
        let colour = (cell.intensity.to_bits(), cell.alpha.to_bits());
        seen.entry(key)
            .and_modify(|held| {
                if *held != Some(colour) {
                    *held = None;
                }
            })
            .or_insert(Some(colour));
    }
    seen.into_iter()
        .filter_map(|(key, colour)| colour.map(|colour| (key, colour)))
        .collect()
}

#[test]
fn colour_of_a_sealed_cell_is_unchanged_across_a_ten_step_pan() {
    let mut config = heat_config(DisplayGrouping::Native);
    config.intensity_mode = IntensityMode::BookScale;
    let history = breathing(config);
    let closed: Vec<Bar> = (0..120).map(|i| bar(i * 1_000, i * 1_000 + 999)).collect();
    let mut blocks = HeatBlocks::default();
    let mut seen: BTreeMap<_, (u32, u32)> = BTreeMap::new();
    let mut compared = 0;
    let mut check = |cells: &[HeatmapCell], what: &str| {
        for (band, colour) in colour_by_band(cells) {
            let first = *seen.entry(band).or_insert(colour);
            if first != colour {
                panic!("{band:?} recoloured by the {what}: {first:?} to {colour:?}");
            }
            compared += 1;
        }
    };
    for step in 0..10_usize {
        let from = step * 6;
        let timeline = BarTimeline::from_bars(from, &closed[from..from + 40], None, None);
        let prices = window(99_600, 100_400);
        let settled = project_settled_grouped(
            &history,
            &timeline,
            prices,
            prices.high - prices.low,
            None,
            &mut blocks,
        );
        check(&settled.bands(), "time pan");
    }
    let timeline = BarTimeline::from_bars(40, &closed[40..80], None, None);
    for step in 0..10_i64 {
        let prices = window(99_600 + 30 * step, 100_000 + 30 * step);
        let settled =
            project_settled_grouped(&history, &timeline, prices, dec("400"), None, &mut blocks);
        check(&settled.bands(), "price pan");
    }
    assert!(compared > 1_000, "{compared}");
}
