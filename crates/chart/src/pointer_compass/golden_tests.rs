//! The compass's readout over fixed geometry, and its two marks as golden
//! paint lists: a 400x200 chart priced 100..200, its gutter at x 400 and a
//! time strip under it.
use super::*;
use quantick_appearance::scene::testkit::{FixedMeasure, assert_golden};

/// The candles' own area — the live lane included, since it shares the
/// price axis, and the indicator band below excluded, since it does not.
const CHART: FlowRect = FlowRect {
    left: 0.0,
    top: 0.0,
    right: 400.0,
    bottom: 200.0,
};

const STRIP: FlowRect = FlowRect {
    left: 0.0,
    top: 200.0,
    right: 400.0,
    bottom: 220.0,
};

/// 2023-11-14 22:13:20 UTC.
const OPEN_MS: i64 = 1_700_000_000_000;

fn scale() -> PriceScale {
    PriceScale::from_range(100.0, 200.0, CHART.top, CHART.bottom).with_decimals(2)
}

fn bar(interval_ms: Option<i64>) -> PointerBar {
    PointerBar {
        slot: 7,
        open_time_unix_ms: OPEN_MS,
        interval_ms,
    }
}

fn read(at: [f32; 2], bar: Option<PointerBar>) -> Option<PointerReadout> {
    readout(Some(at), CHART, &scale(), bar)
}

/// Over the candles, the height is a price and the axis can say which.
#[test]
fn the_pointer_over_the_candles_reads_a_price() {
    let hit = read([10.0, 100.0], None).expect("over the chart");
    assert!(
        (hit.price - 150.0).abs() < 1e-9,
        "half way down a 100..200 scale is 150, got {}",
        hit.price
    );
}

/// The marks follow the mouse and stop existing when it leaves — the whole
/// difference between a compass and a stale annotation.
#[test]
fn a_pointer_off_the_chart_reads_nothing() {
    assert!(
        readout(None, CHART, &scale(), None).is_none(),
        "no pointer over this pane at all"
    );
    assert!(
        read([500.0, 100.0], None).is_none(),
        "out in the gutter, past the canvas"
    );
    assert!(
        read([200.0, 400.0], None).is_none(),
        "below the canvas, on the time strip itself"
    );
}

/// The time half is absent where no bar is, and the readout says so by
/// carrying `None` rather than a number nobody can stand behind.
#[test]
fn empty_canvas_past_the_newest_bar_reads_a_price_but_no_time() {
    let hit = read([390.0, 50.0], None).expect("over the chart");
    assert!(hit.price.is_finite(), "the height is still a price");
    assert_eq!(hit.bar, None, "no bar under the pointer, so no instant");
}

/// And where a bar *is* under the pointer, both halves are there.
#[test]
fn a_bar_under_the_pointer_reads_its_opening_instant() {
    let hit = read([120.0, 50.0], Some(bar(None))).expect("over the chart");
    assert_eq!(hit.bar, Some(bar(None)));
}

/// The scale is the one the axis labels are drawn from, upside down
/// included: a compass that reported the upright price on an inverted
/// chart would be worse than no compass.
#[test]
fn the_reading_follows_the_chart_upside_down() {
    let inverted = scale().with_inverted(true);
    let hit = readout(Some([10.0, 0.0]), CHART, &inverted, None).expect("over the chart");
    assert!(
        (hit.price - 100.0).abs() < 1e-9,
        "the top of an inverted 100..200 scale is the low, got {}",
        hit.price
    );
}

/// Each half is drawn only while its switch is on, the price half only
/// while no other mark owns the pointer's price, and the time half only
/// over a bar.
#[test]
fn the_compass_draws_what_its_switches_and_the_bar_allow() {
    let resolve = |switches, owned, bar| {
        PointerCompass::resolve(Some([120.0, 50.0]), CHART, &scale(), bar, switches, owned)
            .map(|compass| [compass.price, compass.time])
    };
    assert_eq!(resolve([false, false], false, Some(bar(None))), None);
    assert_eq!(
        resolve([true, true], false, Some(bar(None))),
        Some([true, true])
    );
    assert_eq!(
        resolve([true, true], true, Some(bar(None))),
        Some([false, true]),
        "the armed crosshair owns the price"
    );
    assert_eq!(resolve([true, true], false, None), Some([true, false]));
    let outside = PointerCompass::resolve(None, CHART, &scale(), None, [true, true], false);
    assert_eq!(outside, None, "no pointer, no compass");
}

/// The price mark: a five-pixel tick out of the gutter's edge and the tag,
/// both in the axis palette's primary ink on its tag plate.
#[test]
fn the_price_mark_ticks_out_of_the_gutter_into_its_tag() {
    let hit = read([120.0, 50.0], None).expect("over the chart");
    let dark = ResolvedTheme::default();
    assert_golden(
        &price_mark(400.0, &hit, &dark, &FixedMeasure),
        &[
            "segment 400,50 405,50 w1 TextPrimary*1",
            "rect 403,43.5 442,56.5 r2 #373f50ff",
            "text \"175.00\" 406,44.5 TopLeft ChartAxis@11 #d2dae2ff",
        ],
    );
    let light = ResolvedTheme::parse(quantick_appearance::LIGHT).expect("Light parses");
    assert_golden(
        &price_mark(400.0, &hit, &light, &FixedMeasure),
        &[
            "segment 400,50 405,50 w1 TextPrimary*1",
            "rect 403,43.5 442,56.5 r2 #e2e2e2ff",
            "text \"175.00\" 406,44.5 TopLeft ChartAxis@11 #202020ff",
        ],
    );
    // Beside a closed gutter: the chip alone, ending at the strip.
    let closed = scale().with_tag_room(-60.0);
    let hit = readout(Some([120.0, 50.0]), CHART, &closed, None).expect("over the chart");
    assert_golden(
        &price_mark(400.0, &hit, &dark, &FixedMeasure),
        &[
            "plate 361,43.5 400,56.5 r[2.0, 2.0, 2.0, 2.0] #131722ff w1 #d2dae2ff",
            "text \"175.00\" 364,44.5 TopLeft ChartAxis@11 #d2dae2ff",
        ],
    );
}

/// The time mark: a tick down from the strip's rule, the chip centred on
/// the pointer, and the full instant, all clipped to the strip.
#[test]
fn the_time_mark_writes_the_full_instant_under_the_pointer() {
    let hit = read([120.0, 50.0], Some(bar(None))).expect("over the chart");
    let layer = time_mark(STRIP, &hit, TzOffset::new(0), &FixedMeasure).expect("a bar");
    assert_eq!(layer.clip, Some(STRIP), "never past the strip");
    assert!(layer.axes, "the axis palette writes it");
    assert_golden(
        &layer.prims,
        &[
            "segment 120,200 120,205 w1 TextPrimary*1",
            "rect 59.5,204 180.5,216 r2 TagBg*1",
            "text \"Tue 14 Nov '23 22:13:20\" 62.5,205 TopLeft ChartAxis@10 TextPrimary*1",
        ],
    );
}

/// A strip too narrow for the full instant takes the widest shorter true
/// form, and the chip stays clamped inside the strip at its left edge.
#[test]
fn a_narrow_strip_shortens_the_instant_and_clamps_the_chip() {
    let hit = read([2.0, 50.0], Some(bar(None))).expect("over the chart");
    let narrow = FlowRect {
        right: 60.0,
        ..STRIP
    };
    let tz = TzOffset::new(0);
    let (chip, text) = time_tag(narrow, &hit, tz, &FixedMeasure).expect("a bar");
    assert_eq!(text, "22:13:20");
    assert_eq!(chip.width, 40.0, "eight characters at five points each");
    assert_eq!(chip.centre, 23.0, "flush with the strip's left edge");
    let barless = read([2.0, 50.0], None).expect("over the chart");
    assert!(
        time_mark(narrow, &barless, tz, &FixedMeasure).is_none(),
        "no bar, no chip"
    );
}

/// A calendar interval tags the date, never the clock.
#[test]
fn a_calendar_bar_tags_its_date() {
    let day = 86_400_000;
    let hit = read([120.0, 50.0], Some(bar(Some(day)))).expect("over the chart");
    let (_, text) = time_tag(STRIP, &hit, TzOffset::new(0), &FixedMeasure).expect("a bar");
    assert_eq!(text, fmt_pointer_time(OPEN_MS, Some(day), TzOffset::new(0)));
    assert!(!text.contains(':'), "a date, not a clock: {text}");
}

/// A tag claims the rows it is drawn on: its price's, the height of the line it
/// prints below it, both higher where it would hang off the chart, and none for a
/// price that is off it.
#[test]
fn a_tag_claims_the_rows_it_stands_on() {
    let claims = |y, two| tag_claims(CHART, y, two, &FixedMeasure).collect::<Vec<_>>();
    let second = price_tag::SECOND_LINE_PX;
    assert_eq!(claims(50.0, false), [50.0]);
    assert_eq!(claims(50.0, true), [50.0, 50.0 + second]);
    let foot = CHART.bottom;
    let half = crate::constants::AXIS_LABEL_FONT_PX / 2.0;
    assert_eq!(claims(foot, false), [foot - half - 1.0]);
    let held = foot - half - second - 1.0;
    assert_eq!(claims(foot, true), [held, held + second]);
    assert!(claims(foot + 1.0, true).is_empty());
}
