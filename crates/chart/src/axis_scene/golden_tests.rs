//! Golden paint lists of the axes over fixed inputs: a 500x300 chart priced
//! 100..110, its gutter at x 500, in Dark and in Light. Each list is pinned
//! prim by prim, so a moved pixel, a changed colour or a reordered mark shows
//! up as a diff of this file and not as a pixel hunt.
use super::*;
use crate::candle_pixels::crisp_line;
use crate::constants::TIME_LABEL_FONT_PX;
use crate::flow_scene::uncovered::BookStart;
use crate::price_tag::TimeChip;
use crate::style::CandlePreset;
use crate::time_marks::{MarkWeight, TimeMark};
use quantick_appearance::scene::testkit::{FixedMeasure, assert_golden};
use quantick_orderflow::projection::TapeHorizontalGeometry;
use rust_decimal::Decimal;

const CHART: FlowRect = FlowRect {
    left: 0.0,
    top: 0.0,
    right: 500.0,
    bottom: 300.0,
};

fn dark() -> ResolvedTheme {
    ResolvedTheme::default()
}

fn light() -> ResolvedTheme {
    ResolvedTheme::parse(quantick_appearance::LIGHT).expect("the bundled light theme parses")
}

fn scale() -> PriceScale {
    PriceScale::from_range(100.0, 110.0, 0.0, 300.0).with_decimals(2)
}

fn bar(open: i64, close: i64) -> quantick_engine::Bar {
    let (open, close) = (Decimal::from(open), Decimal::from(close));
    quantick_engine::Bar {
        open_time: 0,
        close_time: 0,
        open,
        high: open.max(close),
        low: open.min(close),
        close,
        buy_volume: Decimal::ZERO,
        sell_volume: Decimal::ZERO,
        trade_count: 1,
    }
}

fn axis(scale: &PriceScale) -> PriceAxis<'_> {
    PriceAxis {
        chart: CHART,
        axis_x: 500.0,
        scale,
    }
}

#[test]
fn dark_grid_labels_every_line_but_the_claimed_and_the_clipped() {
    let scale = scale();
    let mut style = ChartStyle::default();
    style.canvas.time_grid_enabled = true;
    let look = GridLook {
        style: &style,
        flow: false,
        time_grid_xs: &[120.0, 360.5],
        pixels_per_point: 1.0,
    };
    // The pointer's chip sits on 106.
    let claims = [scale.y(106.0)].into_iter();
    let prims = grid(&axis(&scale), &look, &dark(), claims, &FixedMeasure);
    assert_golden(
        &prims,
        &[
            "segment 120,0 120,300 w1 #1b202ba6",
            "segment 360.5,0 360.5,300 w1 #1b202ba6",
            "segment 0,300 500,300 w1 #1b202ba6",
            "segment 0,270 500,270 w1 #1b202ba6",
            "text \"101.00\" 506,270 Left ChartAxis@11 TextMuted*1",
            "segment 0,240 500,240 w1 #1b202ba6",
            "text \"102.00\" 506,240 Left ChartAxis@11 TextMuted*1",
            "segment 0,210 500,210 w1 #1b202ba6",
            "text \"103.00\" 506,210 Left ChartAxis@11 TextMuted*1",
            "segment 0,180 500,180 w1 #1b202ba6",
            "text \"104.00\" 506,180 Left ChartAxis@11 TextMuted*1",
            "segment 0,150 500,150 w1 #1b202ba6",
            "text \"105.00\" 506,150 Left ChartAxis@11 TextMuted*1",
            "segment 0,120 500,120 w1 #1b202ba6",
            "segment 0,90 500,90 w1 #1b202ba6",
            "text \"107.00\" 506,90 Left ChartAxis@11 TextMuted*1",
            "segment 0,60 500,60 w1 #1b202ba6",
            "text \"108.00\" 506,60 Left ChartAxis@11 TextMuted*1",
            "segment 0,30 500,30 w1 #1b202ba6",
            "text \"109.00\" 506,30 Left ChartAxis@11 TextMuted*1",
            "segment 0,0 500,0 w1 #1b202ba6",
            "segment 500,0 500,300 w1 #1b202ba6",
        ],
    );
}

#[test]
fn light_grid_snaps_to_device_pixels_at_its_own_spacing_and_size() {
    let scale = scale();
    let theme = light();
    let style = ChartStyle::default();
    let look = GridLook {
        style: &style,
        flow: false,
        time_grid_xs: &[],
        pixels_per_point: 1.5,
    };
    let prims = grid(
        &axis(&scale),
        &look,
        &theme,
        std::iter::empty(),
        &FixedMeasure,
    );
    assert_golden(
        &prims,
        &[
            "segment 0,300 500,300 w1.3333334 #1b202ba6",
            "segment 0,240 500,240 w1.3333334 #1b202ba6",
            "text \"102.00\" 506,240 Left ChartAxis@11.5 AxisInk*1",
            "segment 0,180 500,180 w1.3333334 #1b202ba6",
            "text \"104.00\" 506,180 Left ChartAxis@11.5 AxisInk*1",
            "segment 0,120 500,120 w1.3333334 #1b202ba6",
            "text \"106.00\" 506,120 Left ChartAxis@11.5 AxisInk*1",
            "segment 0,60 500,60 w1.3333334 #1b202ba6",
            "text \"108.00\" 506,60 Left ChartAxis@11.5 AxisInk*1",
            "segment 0,0 500,0 w1.3333334 #1b202ba6",
            "segment 500,0 500,300 w1.3333334 PriceAxisRule*1",
        ],
    );
}

#[test]
fn last_price_dashes_to_the_axis_and_carries_the_progress_line() {
    let scale = scale();
    let candles = CandlePreset::OrderFlow.style();
    let progress = BarProgressReading::Count {
        done: Decimal::from(37),
        target: Decimal::from(100),
        unit: "ticks",
    };
    let up = last_price(
        &axis(&scale),
        &bar(104, 105),
        Some(progress),
        &candles,
        &dark(),
        &FixedMeasure,
    );
    assert_golden(
        &up,
        &[
            "dashed 0,150 500,150 w1 #397b6f8c 4/4",
            "rect 503,143.5 542,166.5 r2 #68e0c9ff",
            "text \"105.00\" 506,144.5 TopLeft ChartAxis@11 #0e121aff",
            "text \"37/100\" 506,155.5 TopLeft ChartAxis@10 #0e121aff",
        ],
    );
    let down = last_price(
        &axis(&scale),
        &bar(105, 104),
        None,
        &candles,
        &light(),
        &FixedMeasure,
    );
    assert_golden(
        &down,
        &[
            "dashed 0,180 500,180 w1 #0000008c 4/4",
            "rect 503,173.5 542,186.5 r2 #000000ff",
            "text \"104.00\" 506,174.5 TopLeft ChartAxis@11 #ffffffff",
        ],
    );
    let off_pane = last_price(
        &axis(&scale),
        &bar(120, 121),
        None,
        &candles,
        &dark(),
        &FixedMeasure,
    );
    assert!(off_pane.is_empty(), "a close off the pane draws nothing");
}

#[test]
fn a_progress_line_too_wide_for_the_gutter_is_set_smaller() {
    let tag = Tag {
        text: "104.00".to_owned(),
        second: Some(("999.9K/999.9K".to_owned(), 55.0)),
        fill: PremultipliedRgba::from_rgb(1, 2, 3),
        ink: PremultipliedRgba::from_rgb(250, 250, 250),
        inside: false,
        edge: None,
    };
    assert_golden(
        &price_tag(500.0, [120.0, CHART.bottom], tag, &FixedMeasure),
        &[
            "rect 503,113.5 561,134.5 r2 #010203ff",
            "text \"104.00\" 506,114.5 TopLeft ChartAxis@11 #fafafaff",
            "text \"999.9K/999.9K\" 506,125.5 TopLeft ChartAxis@8 #fafafaff",
        ],
    );
}

#[test]
fn crosshair_rules_cross_at_the_pointer_and_tag_its_price() {
    let scale = scale();
    let theme = light();
    let prims = crosshair(
        &axis(&scale),
        ([250.0, 75.0], true),
        &theme,
        theme.bookmap(),
        &FixedMeasure,
    );
    assert_golden(
        &prims,
        &[
            "segment 250,0 250,300 w1 #bbc6d0ff",
            "segment 0,75 500,75 w1 #bbc6d0ff",
            "rect 503,68.5 542,81.5 r2 #e2e2e2ff",
            "text \"107.50\" 506,69.5 TopLeft ChartAxis@11 #202020ff",
        ],
    );
    let outside = crosshair(
        &axis(&scale),
        ([501.0, 75.0], true),
        &theme,
        &theme,
        &FixedMeasure,
    );
    assert!(outside.is_empty(), "a pointer off the chart draws no cross");
}

#[test]
fn level_tags_wear_the_drawing_colour_and_skip_levels_off_the_pane() {
    let scale = scale();
    let levels = [
        AxisLevel {
            y: 150.0,
            price: 105.0,
            color: PremultipliedRgba::from_rgb(20, 30, 90),
        },
        AxisLevel {
            y: 301.0,
            price: 99.9,
            color: PremultipliedRgba::from_rgb(200, 30, 30),
        },
    ];
    assert_golden(
        &level_tags(&axis(&scale), levels, &dark(), &FixedMeasure),
        &[
            "rect 503,143.5 542,156.5 r2 #141e5aff",
            "text \"105.00\" 506,144.5 TopLeft ChartAxis@11 #d2dae2ff",
        ],
    );
    assert_golden(
        &level_tags(&axis(&scale), levels, &light(), &FixedMeasure),
        &["text \"105.00\" 506,144.5 TopLeft ChartAxis@11 #141e5aff"],
    );
}

/// One price reads the same on every mark of a gutter, in the decimals its
/// symbol trades in.
#[test]
fn every_price_text_takes_the_decimals_of_the_scale_it_stands_on() {
    let (theme, style) = (dark(), ChartStyle::default());
    let look = GridLook {
        style: &style,
        flow: false,
        time_grid_xs: &[],
        pixels_per_point: 1.0,
    };
    for (expected, decimals) in [("169800", 0), ("46953.43", 2), ("0.00001234", 8)] {
        let price: f64 = expected.parse().expect("a price");
        // Eight ticks tall, the price at mid-height.
        let reach = 4.0 * 0.1_f64.powf(f64::from(decimals));
        let scale = PriceScale::from_range(price - reach, price + reach, 0.0, 300.0)
            .with_decimals(decimals);
        let axis = axis(&scale);
        let middle = [250.0, 150.0];
        let newest = quantick_engine::Bar {
            close: expected.parse().expect("a decimal"),
            ..bar(0, 0)
        };
        let level = AxisLevel {
            y: middle[1],
            price,
            color: PremultipliedRgba::from_rgb(20, 30, 90),
        };
        let pointer = crate::pointer_compass::readout(Some(middle), CHART, &scale, None)
            .expect("over the chart");
        let measure = &FixedMeasure;
        for (mark, prims) in [
            (
                "grid label",
                grid(&axis, &look, &theme, std::iter::empty(), measure),
            ),
            (
                "last-price chip",
                last_price(&axis, &newest, None, &style.candles, &theme, measure),
            ),
            (
                "crosshair tag",
                crosshair(&axis, (middle, true), &theme, &theme, measure),
            ),
            ("level tag", level_tags(&axis, [level], &theme, measure)),
            (
                "pointer mark",
                crate::pointer_compass::price_mark(500.0, &pointer, &theme, measure),
            ),
        ] {
            let texts: Vec<&str> = prims
                .iter()
                .filter_map(|prim| match prim {
                    ScenePrim::Text(run) => Some(run.text.as_str()),
                    _ => None,
                })
                .collect();
            assert!(texts.contains(&expected), "{mark} at {expected}: {texts:?}");
        }
    }
}

#[test]
fn time_strip_rules_its_top_and_steps_its_labels_aside_for_the_chip() {
    let style = ChartStyle::default();
    let mark = |x: f32, text: &str| TimeMark {
        slot: 0,
        x,
        text: text.to_owned(),
        weight: MarkWeight::Clock,
    };
    let marks = [
        mark(60.0, "09:30"),
        mark(200.0, "10:00"),
        mark(340.0, "10:30"),
        mark(470.0, "11:00"),
    ];
    let strip = FlowRect {
        left: 0.0,
        top: 300.0,
        right: 500.0,
        bottom: 322.0,
    };
    let chip = |centre| {
        Some(TimeChip {
            centre,
            width: 40.0,
        })
    };
    let chips = [chip(205.0), chip(480.0)];
    let dark_strip: &[&str] = &[
        "segment 0,300 500,300 w1 #1b202ba6",
        "text \"09:30\" 60,311 Centre ChartAxis@10 TextMuted*1",
        "text \"10:30\" 340,311 Centre ChartAxis@10 TextMuted*1",
    ];
    // Light snaps its rule to a device pixel and writes at its own size.
    let light_strip: &[&str] = &[
        "segment 0,300.4 500,300.4 w0.8 TimeAxisRule*1",
        "text \"09:30\" 60,311 Centre ChartAxis@11.5 AxisInk*1",
        "text \"10:30\" 340,311 Centre ChartAxis@11.5 AxisInk*1",
    ];
    // The book's start is named under its line, inside the candles; the label
    // it would run into stands aside, and it stands aside for the chip.
    let named: &[&str] = &[
        "segment 0,300 500,300 w1 #1b202ba6",
        "segment 340,300 340,306 w1 TextMuted*1",
        "text \"book from 00:00:07\" 335,311 Centre ChartAxis@10 TextMuted*1",
        "text \"09:30\" 60,311 Centre ChartAxis@10 TextMuted*1",
    ];
    let start = |x| Some(BookStart { x, from_ms: 7_000 });
    // Past the layout button: the label under it goes, the book's time moves.
    let beside_button: &[&str] = &[
        "segment 0,300 500,300 w1 #1b202ba6",
        "segment 10,300 10,306 w1 TextMuted*1",
        "text \"book from 00:00:07\" 126,311 Centre ChartAxis@10 TextMuted*1",
        "text \"10:30\" 340,311 Centre ChartAxis@10 TextMuted*1",
    ];
    for (theme, ppp, expected, book, free_from) in [
        (dark(), 1.0, dark_strip, None, 0.0),
        (light(), 1.25, light_strip, None, 0.0),
        (dark(), 1.0, named, start(340.0), 0.0),
        (dark(), 1.0, dark_strip, start(205.0), 0.0),
        (dark(), 1.0, beside_button, start(10.0), 81.0),
    ] {
        let prims = time_strip(
            &TimeStrip {
                strip,
                marks: &marks,
                chips,
                style: &style,
                pixels_per_point: ppp,
                candles_right: 380.0,
                book,
                tz: quantick_engine::civil::TzOffset::new(0),
                free_from,
            },
            &theme,
            &FixedMeasure,
        );
        assert_golden(&prims, expected);
    }
}

/// Beside a closed axis the last price stands in the row for good: the time the book
/// starts slides clear of it and yields only to the pointer's chip.
#[test]
fn the_books_start_is_named_beside_the_last_prices_chip() {
    let start = Some(BookStart {
        x: 490.0,
        from_ms: 7_000,
    });
    let chip = |centre| {
        Some(TimeChip {
            centre,
            width: 40.0,
        })
    };
    let strip = |pointer, last| {
        let strip = TimeStrip {
            strip: FlowRect {
                left: 0.0,
                top: 300.0,
                right: 500.0,
                bottom: 322.0,
            },
            marks: &[],
            chips: [pointer, last],
            style: &ChartStyle::default(),
            pixels_per_point: 1.0,
            candles_right: 500.0,
            book: start,
            tz: quantick_engine::civil::TzOffset::new(0),
            free_from: 0.0,
        };
        time_strip(&strip, &dark(), &FixedMeasure)
    };
    // Slid until the two touch, whatever the chip's edge rounds to.
    for tenth in 0..200 {
        let last = chip(460.0 + tenth as f32 * 0.1);
        assert_eq!(strip(None, last).len(), 3, "{last:?}");
    }
    for (pointer, named) in [(None, true), (chip(420.0), false)] {
        let mut lines = vec!["segment 0,300 500,300 w1 #1b202ba6"];
        lines.extend(
            named
                .then_some([
                    "segment 490,300 490,306 w1 TextMuted*1",
                    "text \"book from 00:00:07\" 412,311 Centre ChartAxis@10 TextMuted*1",
                ])
                .into_iter()
                .flatten(),
        );
        assert_golden(&strip(pointer, chip(480.0)), &lines);
    }
}

#[test]
fn lane_axis_centres_the_window_pins_the_warning_and_clips_to_its_strip() {
    let strip = FlowRect {
        left: 380.0,
        top: 300.0,
        right: 500.0,
        bottom: 322.0,
    };
    let lagging = LaneAxis {
        strip,
        window_ms: 60_000,
        tape_age: Some(quantick_orderflow::TapeAge::Behind(90_000)),
        clock: None,
        free_from: 0.0,
    };
    let layer = lane_axis(&lagging, &dark(), &FixedMeasure);
    assert_eq!(layer.clip, Some(strip));
    assert!(layer.axes, "the lane's axis wears the axis palette");
    assert_golden(
        &layer.prims,
        &["text \"no print for 1 min 30 s\" 388,306 TopLeft ChartAxis@10 Warn*1"],
    );
    let wide = FlowRect { left: 0.0, ..strip };
    let geometry = TapeHorizontalGeometry {
        max_radius: 10.0,
        price_inset_px: 4.0,
        inset_px: 10.0,
        span_px: 480.0,
        display_gain: 1.0,
    };
    let clocked = LaneAxis {
        strip: wide,
        window_ms: 60_000,
        tape_age: None,
        clock: Some((
            1_700_000_000_000,
            quantick_engine::civil::TzOffset::new(-180),
            geometry,
        )),
        free_from: 0.0,
    };
    assert_golden(
        &lane_axis(&clocked, &light(), &FixedMeasure).prims,
        &[
            "text \"tape · 1 min\" 220,306 TopLeft ChartAxis@10 AxisInk*1",
            "text \"19:12:30\" 90,311 Centre ChartAxis@10 AxisInk*1",
            "text \"19:12:40\" 170,311 Centre ChartAxis@10 AxisInk*1",
            "text \"19:13:00\" 330,311 Centre ChartAxis@10 AxisInk*1",
            "text \"19:13:10\" 410,311 Centre ChartAxis@10 AxisInk*1",
        ],
    );
}

/// The horizontal gridlines of `prims`, as `(y, width)`, and the price
/// labels' heights.
fn grid_rows(prims: &[ScenePrim], chart: FlowRect) -> (Vec<(f32, f32)>, Vec<f32>) {
    let mut lines = Vec::new();
    let mut labels = Vec::new();
    for prim in prims {
        match prim {
            ScenePrim::Segment([from, to], line)
                if from[0] == chart.left && to[0] == chart.right =>
            {
                lines.push((from[1], line.width));
            }
            ScenePrim::Text(run) => labels.push(run.at[1]),
            _ => {}
        }
    }
    (lines, labels)
}

/// Light lands a theme-owned candle grid on whole device pixels at every
/// scale, moving each line by under half a device pixel and never a label;
/// a grid the trader coloured, an order-flow pane's and Dark's keep their
/// raw price coordinates at one point wide.
#[test]
fn light_grid_aligns_at_each_dpi_without_moving_prices_or_excluded_grids() {
    let scale = PriceScale::from_range(92.345, 113.28, 0.0, 300.0);
    let explicit = {
        let mut style = ChartStyle::default();
        style.ownership.grid = Inheritance::Explicit;
        style
    };
    let inherited = ChartStyle::default();
    for dpi in [1.0, 1.5, 2.0] {
        let paint = |theme: &ResolvedTheme, style: &ChartStyle, flow: bool| {
            let look = GridLook {
                style,
                flow,
                time_grid_xs: &[],
                pixels_per_point: dpi,
            };
            grid(
                &axis(&scale),
                &look,
                theme,
                std::iter::empty(),
                &FixedMeasure,
            )
        };
        // Every line at its price's own height, one point wide.
        let unsnapped = |theme: &ResolvedTheme| -> Vec<(f32, f32)> {
            let (lo, hi) = scale.range();
            price_grid_ticks(theme, lo, hi, 300.0)
                .into_iter()
                .map(|tick| (scale.y(tick), 1.0))
                .filter(|&(y, _)| (0.0..=300.0).contains(&y))
                .collect()
        };
        let (raw, raw_labels) = grid_rows(&paint(&light(), &explicit, false), CHART);
        assert_eq!(
            raw,
            unsnapped(&light()),
            "{dpi}: a grid the trader coloured"
        );
        for (theme, style, flow) in [
            (light(), &inherited, true),
            (dark(), &inherited, false),
            (dark(), &explicit, false),
        ] {
            let kept = grid_rows(&paint(&theme, style, flow), CHART).0;
            assert_eq!(kept, unsnapped(&theme), "{dpi}: an excluded grid");
        }
        let (aligned, labels) = grid_rows(&paint(&light(), &inherited, false), CHART);
        assert_eq!(labels, raw_labels, "{dpi}: the labels stay on their prices");
        assert_eq!(aligned.len(), raw.len());
        let width = crisp_line(0.0, 1.0, dpi).1;
        let mut displaced = false;
        for (&(y, line), &(raw_y, raw_width)) in aligned.iter().zip(&raw) {
            assert_eq!(raw_width, 1.0, "an explicit grid keeps its stroke");
            assert_eq!(line, width, "{dpi}: as thick as the candle contour");
            let top_edge = (y - width / 2.0) * dpi;
            assert!(
                (top_edge - top_edge.round()).abs() < 0.001,
                "{dpi}: {top_edge}"
            );
            assert!((y - raw_y).abs() <= 0.5001 / dpi, "{dpi}: {y} from {raw_y}");
            displaced |= (y - raw_y).abs() > 0.0001;
        }
        assert!(
            displaced,
            "{dpi}: the fixture must land between device pixels"
        );
    }
}

/// Beside a closed gutter the grid writes no number, only a ruler tick on the
/// strip, the last price is an arrow that fills it, and the crosshair's tag and a
/// level's end at it, outlined on the ground.
#[test]
fn a_closed_gutter_rules_its_strip_and_takes_its_tags_inside_the_plot() {
    let scale = scale().with_tag_room(-60.0);
    let axis = axis(&scale);
    let theme = dark();
    let mut style = ChartStyle::default();
    style.canvas.time_grid_enabled = false;
    let look = GridLook {
        style: &style,
        flow: false,
        time_grid_xs: &[],
        pixels_per_point: 1.0,
    };
    // A claim hides a number, never a tick.
    let claims = [scale.y(106.0)].into_iter();
    let prims = grid(&axis, &look, &theme, claims, &FixedMeasure);
    assert!(quantick_appearance::scene::texts(&prims).next().is_none());
    let ticks = (prims.iter()).filter(|prim| {
        matches!(
            prim,
            ScenePrim::Segment([[503.0, _], _] | [_, [503.0, _]], _)
        )
    });
    assert_eq!(ticks.count(), 11, "one for every grid price: {prims:?}");

    // The numbers come back on their own, where the open grid writes them,
    // ending where a tag's text ends; an open gutter holds its own.
    let claims = || [scale.y(106.0)].into_iter();
    let ground = theme.color(Token::Canvas);
    let numbers = strip_numbers(&axis, ground, &theme, claims(), &FixedMeasure);
    let open = PriceScale::from_range(100.0, 110.0, 0.0, 300.0).with_decimals(2);
    let open = PriceAxis {
        scale: &open,
        ..axis
    };
    assert_eq!(
        grid_rows(&numbers, CHART).1,
        grid_rows(&grid(&open, &look, &theme, claims(), &FixedMeasure), CHART).1
    );
    assert_golden(
        &numbers[..2],
        &[
            "rect 461,263.5 500,276.5 r2 #131722ff",
            "text \"101.00\" 497,270 Right ChartAxis@11 #96a0afff",
        ],
    );
    assert!(strip_numbers(&open, ground, &theme, claims(), &FixedMeasure).is_empty());

    let candles = CandlePreset::OrderFlow.style();
    assert_golden(
        &last_price(&axis, &bar(104, 105), None, &candles, &theme, &FixedMeasure),
        &[
            "dashed 0,150 500,150 w1 #397b6f8c 4/4",
            "polygon 496,150 500,143.5 505,143.5 505,156.5 500,156.5 #68e0c9ff",
        ],
    );
    let level = AxisLevel {
        y: 150.0,
        price: 105.0,
        color: PremultipliedRgba::from_rgb(240, 180, 60),
    };
    assert_golden(
        &level_tags(&axis, [level], &theme, &FixedMeasure),
        &[
            "plate 461,143.5 500,156.5 r[2.0, 2.0, 2.0, 2.0] #131722ff w1 #f0b43cff",
            "text \"105.00\" 464,144.5 TopLeft ChartAxis@11 #f0b43cff",
        ],
    );
    let cross = crosshair(&axis, ([250.0, 75.0], true), &theme, &theme, &FixedMeasure);
    assert_golden(
        &cross[2..],
        &[
            "plate 461,68.5 500,81.5 r[2.0, 2.0, 2.0, 2.0] #131722ff w1 #d2dae2ff",
            "text \"107.50\" 464,69.5 TopLeft ChartAxis@11 #d2dae2ff",
        ],
    );
}

/// A closed axis's numbers read over candles and heatmap alike: whatever the
/// window's theme, each has an opaque plate of the plot's own ground under all of
/// it, and an ink that stands off that ground, the dark order-flow plot included.
#[test]
fn a_closed_axis_number_reads_on_the_ground_it_stands_on() {
    let scale = scale().with_tag_room(-60.0);
    let axis = axis(&scale);
    for theme in [dark(), light()] {
        let grounds = [
            theme.color(Token::ChartCanvas),
            theme.bookmap().color(Token::Canvas),
            color::TRANSPARENT,
        ];
        for ground in grounds {
            let prims = strip_numbers(&axis, ground, &theme, [].into_iter(), &FixedMeasure);
            assert!(prims.len() > 4, "{prims:?}");
            for pair in prims.chunks(2) {
                let [
                    ScenePrim::Rect(plate, _, Ink::Rgba(under)),
                    ScenePrim::Text(run),
                ] = pair
                else {
                    panic!("a plate, then its number: {pair:?}");
                };
                let Ink::Rgba(ink) = run.ink else {
                    panic!("an ink fitted to its ground: {run:?}");
                };
                let ratio = contrast::contrast_ratio(ink, *under);
                assert!(under.a() == u8::MAX && ratio >= 4.5, "{ground:?}: {ratio}");
                if ground.a() > 0 {
                    assert_eq!(*under, ground);
                }
                let [width, height] = FixedMeasure.measure(&run.text, run.font, run.size);
                assert!(plate[0] < run.at[0] - width && run.at[0] < plate[2]);
                assert!(plate[3] - plate[1] > height);
            }
        }
    }
}

/// No price tag hangs into the time row under its plot: on the plot's last rows
/// it stands with its foot on the last one, its line still at its price, and a tag
/// that fits is not moved. Beside a closed gutter the last price has no tag.
#[test]
fn a_price_tag_on_the_last_rows_stops_at_the_plots_foot() {
    let theme = dark();
    let candles = CandlePreset::OrderFlow.style();
    let progress = Some(BarProgressReading::Remaining {
        length_ms: 60_000,
        remaining_ms: 40_000,
    });
    for scale in [scale(), scale().with_tag_room(-60.0)] {
        let axis = axis(&scale);
        let close = |price: i64| quantick_engine::Bar {
            close: Decimal::new(price, 1),
            ..bar(104, 104)
        };
        let last = |price, progress| {
            last_price(
                &axis,
                &close(price),
                progress,
                &candles,
                &theme,
                &FixedMeasure,
            )
        };
        let color = PremultipliedRgba::from_rgb(240, 180, 60);
        let level = AxisLevel {
            y: 299.0,
            price: 100.0,
            color,
        };
        let pointer = crate::pointer_compass::readout(Some([250.0, 299.0]), CHART, &scale, None)
            .expect("over the chart");
        for (tag, prims, foot) in [
            ("one line", last(1000, None), CHART.bottom),
            ("two lines", last(1000, progress), CHART.bottom),
            ("two that nearly fit", last(1005, progress), CHART.bottom),
            (
                "two that fit",
                last(1010, progress),
                270.0 + 5.5 + 10.0 + 1.0,
            ),
            (
                "the crosshair's",
                crosshair(&axis, ([250.0, 299.0], true), &theme, &theme, &FixedMeasure),
                CHART.bottom,
            ),
            (
                "a drawing's",
                level_tags(&axis, [level], &theme, &FixedMeasure),
                CHART.bottom,
            ),
            (
                "the pointer's",
                crate::pointer_compass::price_mark(500.0, &pointer, &theme, &FixedMeasure),
                CHART.bottom,
            ),
        ] {
            let last = tag.starts_with("one") || tag.starts_with("two");
            if last && scale.inside_tags().is_some() {
                continue;
            }
            let ends = prims.iter().find_map(|prim| match prim {
                ScenePrim::Rect(plate, ..) => Some(plate[3]),
                ScenePrim::Plate(plate, _, _, edge) => {
                    Some(plate[3] + edge.map_or(0.0, |edge| edge.width / 2.0))
                }
                _ => None,
            });
            assert_eq!(ends.expect("a tag"), foot, "{tag}: {prims:?}");
        }
        let ScenePrim::Dashed(line, ..) = &last(1000, progress)[0] else {
            panic!("the last price's line first");
        };
        assert_eq!(line[1], [500.0, 300.0], "the line stays at its price");
    }
}

/// Beside a closed gutter the last price covers no candle: its line and arrow are
/// all it paints on the plot, and the number stands in the time row, clear of the
/// corner button's place and in the open tag's colours. A row too narrow drops the
/// counter first, and an open gutter has no chip.
#[test]
fn a_closed_gutter_writes_the_last_price_in_the_time_row() {
    let closed = scale().with_tag_room(-60.0);
    let progress = Some(BarProgressReading::Remaining {
        length_ms: 60_000,
        remaining_ms: 40_000,
    });
    let row = |left: f32| FlowRect {
        left,
        top: 300.0,
        right: 505.0,
        bottom: 322.0,
    };
    let candles = CandlePreset::OrderFlow.style();
    let newest = bar(104, 105);
    for theme in [dark(), light()] {
        let mark = |scale: &PriceScale, left: f32| {
            let reading = (&newest, progress);
            LastPrice::of(
                &axis(scale),
                row(left),
                reading,
                &candles,
                &theme,
                1.0,
                &FixedMeasure,
            )
        };
        let chip = |scale: &PriceScale, left: f32| mark(scale, left).chip;
        let texts = |chip: &RowChip| {
            let texts = quantick_appearance::scene::texts(&chip.prims);
            texts.map(str::to_owned).collect::<Vec<_>>()
        };
        assert_eq!(chip(&scale(), 0.0), None, "the open gutter has its tag");
        let full = chip(&closed, 0.0).expect("room for all of it");
        assert_eq!(texts(&full), ["105.00", "00:40"]);
        let on_the_labels_line = |prim: &ScenePrim| match prim {
            ScenePrim::Text(run) => (run.at[1], run.size) == (311.0, TIME_LABEL_FONT_PX),
            _ => true,
        };
        assert!(full.prims.iter().all(on_the_labels_line));
        let [left, top, right, bottom] = full.bounds;
        assert_eq!((top, bottom, right), (301.0, 319.0, 474.0));
        let beside = RowChip::beside(Some(&full), row(0.0));
        assert!(beside.right < left, "the row's other marks end before it");

        let open_tag = last_price(
            &axis(&scale()),
            &newest,
            None,
            &candles,
            &theme,
            &FixedMeasure,
        );
        let fill = |prims: &[ScenePrim]| {
            let fill = prims.iter().find_map(|prim| match prim {
                ScenePrim::Rect(_, _, ink) => Some(*ink),
                _ => None,
            });
            fill.expect("a plate")
        };
        assert_eq!(fill(&full.prims), fill(&open_tag));

        let short = chip(&closed, left + 5.0).expect("room for the price");
        assert_eq!(texts(&short), ["105.00"]);
        assert_eq!(short.bounds[2], right);
        assert_eq!(chip(&closed, right - 10.0), None);

        let (open, shut) = (mark(&scale(), 0.0), mark(&closed, 0.0));
        assert_eq!(open.claims[0], 150.0);
        assert!(open.claims.len() > 1, "the tag's second line");
        assert_eq!(shut.claims, [150.0], "an arrow is one row");
        assert!(open.repaint_after_ms.is_some() && shut.repaint_after_ms.is_some());
        let [
            ScenePrim::Dashed(..),
            ScenePrim::Polygon(arrow, _),
            chip @ ..,
        ] = &shut.prims[..]
        else {
            panic!("a line and an arrow first: {shut:?}");
        };
        assert_eq!(chip, full.prims, "and no plate on the plot");
        let tip = arrow.iter().map(|at| at[0]).fold(f32::MAX, f32::min);
        assert_eq!(tip, 496.0, "four points into the plot");
    }
}
