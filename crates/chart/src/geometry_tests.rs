use super::*;
use rust_decimal::Decimal;
use std::str::FromStr as _;

/// The legend's value cell speaks the axis' own abbreviations, and a
/// missing value is a blank, never a `NaN`.
#[test]
fn compact_values_share_the_axis_spellings() {
    assert_eq!(compact_value(70.0), "70.00");
    assert_eq!(compact_value(-3.25), "-3.25");
    assert_eq!(compact_value(1_234.0), "1.23K");
    assert_eq!(compact_value(-2_500_000.0), "-2.50M");
    assert_eq!(compact_value(7.2e9), "7.20B");
    assert_eq!(compact_value(f64::NAN), "—");
    assert_eq!(compact_value(f64::INFINITY), "—");
}

fn bar(low: &str, high: &str) -> Bar {
    let l = Decimal::from_str(low).unwrap();
    let h = Decimal::from_str(high).unwrap();
    Bar {
        open_time: 0,
        close_time: 0,
        open: l,
        high: h,
        low: l,
        close: h,
        buy_volume: Decimal::ZERO,
        sell_volume: Decimal::ZERO,
        trade_count: 1,
    }
}

fn ohlc(open: &str, high: &str, low: &str, close: &str) -> Bar {
    Bar {
        open_time: 0,
        close_time: 0,
        open: Decimal::from_str(open).unwrap(),
        high: Decimal::from_str(high).unwrap(),
        low: Decimal::from_str(low).unwrap(),
        close: Decimal::from_str(close).unwrap(),
        buy_volume: Decimal::ZERO,
        sell_volume: Decimal::ZERO,
        trade_count: 1,
    }
}

#[test]
fn empty_range_has_no_scale() {
    assert!(PriceScale::auto(&[], None, 0.0, 100.0, 0.05).is_none());
}

/// With bars in view the window is theirs, exactly as before the fallback
/// existed.
#[test]
fn a_populated_view_scales_to_what_it_shows() {
    let bars = vec![bar("100.0", "110.0")];
    let window = price_window(&bars, None, None, Some((1.0, 2.0)), None, 0.0, 100.0).unwrap();
    let expected = PriceScale::auto(&bars, None, 0.0, 100.0, AUTO_PAD_FRAC).unwrap();
    assert_eq!(window, expected, "the fallback must not shadow real bars");
}

/// With the tape on, the fit includes the tape's own price range, so the
/// live price never leaves the axis while the candles are panned into a
/// past that traded elsewhere. A tape inside the bars changes nothing.
#[test]
fn the_fit_keeps_the_tape_on_the_axis() {
    let bars = vec![bar("100.0", "110.0")];
    let window = price_window(&bars, None, Some((120.0, 125.0)), None, None, 0.0, 100.0)
        .expect("bars in view");
    let (lo, hi) = window.range();
    assert!(
        lo < 100.0 && hi > 125.0,
        "bars and tape, padded: {lo}..{hi}"
    );
    let inside = price_window(&bars, None, Some((102.0, 104.0)), None, None, 0.0, 100.0);
    assert_eq!(
        inside,
        PriceScale::auto(&bars, None, 0.0, 100.0, AUTO_PAD_FRAC),
        "a tape inside the bars leaves the fit alone"
    );
}

/// The regression behind the dark chart: an empty view used to yield no
/// scale at all, and the frame was abandoned with only its background
/// painted.
#[test]
fn an_empty_view_holds_the_last_window_instead_of_going_blank() {
    let newest = bar("100.0", "110.0");
    let window = price_window(
        &[],
        None,
        None,
        Some((50.0, 60.0)),
        Some(&newest),
        0.0,
        100.0,
    )
    .expect("an empty view still draws");
    assert_eq!(window.range(), (50.0, 60.0), "the axis holds still");
}

#[test]
fn an_empty_view_with_no_history_falls_back_to_the_newest_bar() {
    let newest = bar("100.0", "110.0");
    let window = price_window(&[], None, None, None, Some(&newest), 0.0, 100.0)
        .expect("the market is there");
    let (lo, hi) = window.range();
    assert!(
        lo < 100.0 && hi > 110.0,
        "the newest bar, padded: {lo}..{hi}"
    );
}

#[test]
fn with_no_data_at_all_there_is_still_nothing_to_scale() {
    assert!(price_window(&[], None, None, None, None, 0.0, 100.0).is_none());
}

#[test]
fn hi_maps_to_top_and_lo_to_bottom() {
    let bars = vec![bar("100.0", "110.0")];
    let scale = PriceScale::auto(&bars, None, 0.0, 100.0, 0.0).unwrap();
    // With zero padding, 110 -> top (0), 100 -> bottom (100).
    assert!((scale.y(110.0) - 0.0).abs() < 0.001, "{}", scale.y(110.0));
    assert!((scale.y(100.0) - 100.0).abs() < 0.001, "{}", scale.y(100.0));
    // Midpoint price -> midpoint pixel.
    assert!((scale.y(105.0) - 50.0).abs() < 0.001, "{}", scale.y(105.0));
}

#[test]
fn partial_bar_extends_the_range() {
    let bars = vec![bar("100.0", "110.0")];
    let partial = bar("90.0", "120.0");
    let scale = PriceScale::auto(&bars, Some(&partial), 0.0, 100.0, 0.0).unwrap();
    // The partial's 120/90 now bound the range.
    assert!((scale.y(120.0) - 0.0).abs() < 0.001);
    assert!((scale.y(90.0) - 100.0).abs() < 0.001);
}

#[test]
fn flat_range_maps_to_the_middle() {
    let bars = vec![bar("100.0", "100.0")];
    let scale = PriceScale::auto(&bars, None, 0.0, 100.0, 0.0).unwrap();
    assert!((scale.y(100.0) - 50.0).abs() < 0.001);
}

#[test]
fn price_at_is_the_inverse_of_y() {
    let bars = vec![bar("100.0", "110.0")];
    let scale = PriceScale::auto(&bars, None, 0.0, 100.0, 0.0).unwrap();
    for price in [100.0, 103.0, 107.5, 110.0] {
        let y = scale.y(price);
        assert!(
            (scale.price_at(y) - price).abs() < 1e-6,
            "price_at(y({price})) != {price}"
        );
    }
}

#[test]
fn an_inverted_scale_maps_low_to_the_top() {
    let scale = PriceScale::from_range(100.0, 110.0, 0.0, 100.0).with_inverted(true);
    assert!(scale.is_inverted());
    assert!((scale.y(100.0) - 0.0).abs() < 0.001);
    assert!((scale.y(110.0) - 100.0).abs() < 0.001);
    assert!((scale.y(105.0) - 50.0).abs() < 0.001);
    // The range stays ordered as prices; orientation is not a reversal
    // of the bounds.
    assert_eq!(scale.range(), (100.0, 110.0));
    assert!(scale.px_per_price() > 0.0, "density has no orientation");
}

#[test]
fn price_at_is_the_inverse_of_y_upside_down() {
    let scale = PriceScale::from_range(100.0, 110.0, 0.0, 100.0).with_inverted(true);
    for price in [100.0, 103.0, 107.5, 110.0] {
        let y = scale.y(price);
        assert!(
            (scale.price_at(y) - price).abs() < 1e-6,
            "price_at(y({price})) != {price}"
        );
    }
}

#[test]
fn wicks_survive_the_flip() {
    // high 110 / low 90 around a 100–105 body, upside down: the low's
    // wick rides above the body on screen, the high's below.
    let scale = PriceScale::from_range(90.0, 110.0, 0.0, 200.0).with_inverted(true);
    let bar = ohlc("100.0", "110.0", "90.0", "105.0");
    let geometry = candle_geometry(&scale, &bar, 50.0, 4.0, 1.0);
    let upper = geometry.upper_wick.expect("the low's wick, on top");
    let lower = geometry.lower_wick.expect("the high's wick, below");
    assert!((upper.top - scale.y(90.0)).abs() < 0.001);
    assert!((upper.bottom - geometry.body.top).abs() < 0.001);
    assert!((lower.top - geometry.body.bottom).abs() < 0.001);
    assert!((lower.bottom - scale.y(110.0)).abs() < 0.001);
}

#[test]
fn nice_ticks_are_round_and_in_range() {
    let ticks = nice_ticks(100.0, 110.0, 5);
    assert!(!ticks.is_empty());
    for t in &ticks {
        assert!(*t >= 100.0 && *t <= 110.0, "tick {t} out of range");
    }
    let step = ticks[1] - ticks[0];
    for pair in ticks.windows(2) {
        assert!((pair[1] - pair[0] - step).abs() < 1e-9);
    }
    // 100..110 targeting ~5 gives a round 2.0 step: 100,102,...,110.
    assert!((step - 2.0).abs() < 1e-9, "step = {step}");
}

#[test]
fn nice_ticks_handles_degenerate_ranges() {
    assert!(nice_ticks(100.0, 100.0, 5).is_empty());
    assert!(nice_ticks(110.0, 100.0, 5).is_empty());
    assert!(nice_ticks(100.0, 110.0, 0).is_empty());
}

#[test]
fn axis_labels_are_round_numbers_sharing_one_unit() {
    // An axis 120 px tall: what a fifth of a laptop-sized chart comes to.
    let labels = |lo: f64, hi: f64| -> Vec<String> {
        axis_labels(lo, hi, 120.0)
            .into_iter()
            .map(|(_, label)| label)
            .collect()
    };

    // A CVD in the millions: one unit for the whole column, because a
    // column mixing "900000" and "1M" is a column you read twice.
    assert_eq!(labels(0.0, 4.0e6), vec!["0", "1M", "2M", "3M", "4M"]);
    assert_eq!(labels(0.0, 4.0e3), vec!["0", "1K", "2K", "3K", "4K"]);
    // A finer step keeps its decimal rather than rounding two labels onto
    // the same number.
    assert_eq!(labels(0.0, 1.2e6), vec!["0", "0.5M", "1.0M"]);
    // An oscillator: plain integers, no suffix, no decimals.
    assert_eq!(labels(0.0, 100.0), vec!["0", "20", "40", "60", "80", "100"]);

    // A ratio near 1: the step decides the decimals, so no label is
    // rounded into its neighbour — or into a value it does not sit at.
    let ratio = axis_labels(0.9, 1.1, 120.0);
    let printed: Vec<&String> = ratio.iter().map(|(_, label)| label).collect();
    let unique: std::collections::BTreeSet<_> = printed.iter().collect();
    assert_eq!(
        unique.len(),
        printed.len(),
        "no repeated labels: {printed:?}"
    );
    for (tick, label) in &ratio {
        let value: f64 = label.parse().expect("a plain number near 1");
        assert!(
            (value - tick).abs() < 1e-9,
            "{label} must not round {tick} away"
        );
    }
}

#[test]
fn a_degenerate_range_labels_nothing_instead_of_guessing() {
    assert!(axis_labels(5.0, 5.0, 120.0).is_empty());
    assert!(axis_labels(f64::NAN, 1.0, 120.0).is_empty());
    // An axis with no height cannot be measured for room; it still labels
    // round numbers rather than dividing by zero.
    assert!(!axis_labels(0.0, 10.0, 0.0).is_empty());
}

/// The bug this ask exists for, measured on a running chart: a 163 px CVD
/// pane spanning roughly -30..30 asked for three labels, `nice_ticks`
/// rounded that down to one, and the pane read as a band with a number
/// floating in it.
#[test]
fn an_axis_asks_for_labels_generously_and_thins_them_to_fit() {
    assert_eq!(tick_target(40.0), 2, "a short axis still asks for two");
    assert_eq!(tick_target(163.0), 8);
    assert_eq!(tick_target(f32::NAN), AXIS_MIN_TICKS);

    assert_eq!(
        nice_ticks(-30.7, 29.4, 3).len(),
        1,
        "the shape of the bug, kept as evidence: a modest ask rounds to one"
    );
    let fitted = axis_labels(-30.7, 29.4, 163.0);
    assert!(
        fitted.len() >= 3,
        "asking generously gets the pane a scale: {fitted:?}"
    );

    // And the ask is not blindly honoured. Over 0..100 a 163 px axis is
    // handed eleven labels 16 px apart — texture, not numbers — so every
    // other one goes, and what stays is still round.
    assert_eq!(nice_ticks(0.0, 100.0, 8).len(), 11);
    let thinned = axis_labels(0.0, 100.0, 163.0);
    assert_eq!(
        thinned
            .iter()
            .map(|(_, label)| label.as_str())
            .collect::<Vec<_>>(),
        vec!["0", "20", "40", "60", "80", "100"]
    );
}

/// `nice_ticks` walks the range by adding `step`, so a sub-unit step lands
/// on `-2.8e-17` where zero belongs. Printed naively that is `-0.0` on the
/// one label a flow pane is read against — a normalised oscillator or a
/// per-contract delta hits it, a CVD in the thousands never does, which is
/// why every other test here passes over it.
#[test]
fn the_zero_label_survives_a_step_that_is_not_exact_in_binary() {
    for (lo, hi) in [(-0.324, 0.324), (-0.756, 0.756), (-0.19, 0.03)] {
        let labels: Vec<String> = axis_labels(lo, hi, 163.0)
            .into_iter()
            .map(|(_, label)| label)
            .collect();
        assert!(
            labels.iter().any(|label| label == "0"),
            "{lo}..{hi} must label its zero as zero: {labels:?}"
        );
        assert!(
            !labels.iter().any(|label| label.starts_with('-')
                && label.parse::<f64>().is_ok_and(|value| value == 0.0)),
            "and never as a negative nothing: {labels:?}"
        );
    }
}

#[test]
fn tick_decimals_are_the_fewest_that_write_the_step_back() {
    assert_eq!(tick_decimals(250.0), 0);
    assert_eq!(tick_decimals(1.0), 0);
    // 2500 shown in thousands: "2.5k", never "2k" twice in a column.
    assert_eq!(tick_decimals(2.5), 1);
    assert_eq!(tick_decimals(0.05), 2);
    assert_eq!(tick_decimals(0.0), 0, "a degenerate step asks for nothing");
}

#[test]
fn bull_and_bear_bodies_share_the_same_price_bounds() {
    let scale = PriceScale::from_range(90.0, 120.0, 0.0, 300.0);
    let bull = candle_geometry(&scale, &ohlc("100", "115", "95", "110"), 50.0, 3.0, 1.0);
    let bear = candle_geometry(&scale, &ohlc("110", "115", "95", "100"), 50.0, 3.0, 1.0);

    assert_eq!(bull.body, bear.body);
    assert_eq!(bull.upper_wick, bear.upper_wick);
    assert_eq!(bull.lower_wick, bear.lower_wick);
    assert_eq!(
        bull.body,
        PixelRect {
            left: 47.0,
            right: 53.0,
            top: 100.0,
            bottom: 200.0,
        }
    );
}

#[test]
fn doji_body_has_centered_minimum_height() {
    let scale = PriceScale::from_range(90.0, 110.0, 0.0, 200.0);
    let geometry = candle_geometry(&scale, &ohlc("100", "105", "95", "100"), 25.0, 2.0, 3.0);

    assert!((geometry.body.top - 98.5).abs() < 0.001);
    assert!((geometry.body.bottom - 101.5).abs() < 0.001);
    assert!((geometry.body.bottom - geometry.body.top - 3.0).abs() < 0.001);
    assert_eq!(geometry.upper_wick.unwrap().bottom, geometry.body.top);
    assert_eq!(geometry.lower_wick.unwrap().top, geometry.body.bottom);
}

#[test]
fn short_body_expands_around_its_original_midpoint() {
    let scale = PriceScale::from_range(90.0, 110.0, 0.0, 200.0);
    let bar = ohlc("100", "105", "95", "100.1");
    let raw_midpoint = f32::midpoint(scale.y(100.0), scale.y(100.1));
    let geometry = candle_geometry(&scale, &bar, 25.0, 2.0, 4.0);

    assert!((geometry.body.bottom - geometry.body.top - 4.0).abs() < 0.001);
    assert!((f32::midpoint(geometry.body.top, geometry.body.bottom) - raw_midpoint).abs() < 0.001);
}

#[test]
fn zero_length_wicks_are_omitted() {
    let scale = PriceScale::from_range(90.0, 110.0, 0.0, 200.0);
    let geometry = candle_geometry(&scale, &ohlc("100", "105", "100", "105"), 25.0, 2.0, 1.0);

    assert!(geometry.upper_wick.is_none());
    assert!(geometry.lower_wick.is_none());
}

#[test]
fn wick_segments_end_at_body_edges_and_never_cross_it() {
    let scale = PriceScale::from_range(90.0, 120.0, 0.0, 300.0);
    let geometry = candle_geometry(&scale, &ohlc("100", "115", "95", "110"), 50.0, 3.0, 1.0);
    let upper = geometry.upper_wick.unwrap();
    let lower = geometry.lower_wick.unwrap();

    assert!(upper.bottom - upper.top > 0.0);
    assert!(upper.top < upper.bottom);
    assert_eq!(upper.bottom, geometry.body.top);
    assert!(lower.bottom - lower.top > 0.0);
    assert!(lower.top < lower.bottom);
    assert_eq!(lower.top, geometry.body.bottom);
}

#[test]
fn minimum_body_can_cover_wick_prices_without_crossing_segments() {
    let scale = PriceScale::from_range(99.0, 101.0, 0.0, 20.0);
    let geometry = candle_geometry(
        &scale,
        &ohlc("100", "100.05", "99.95", "100"),
        10.0,
        2.0,
        4.0,
    );

    assert_eq!(geometry.body.bottom - geometry.body.top, 4.0);
    assert!(geometry.upper_wick.is_none());
    assert!(geometry.lower_wick.is_none());
}

#[test]
fn non_finite_dimensions_and_scale_produce_finite_safe_geometry() {
    let invalid_scale = PriceScale {
        lo: f64::NAN,
        hi: f64::INFINITY,
        top: f32::NAN,
        bottom: f32::INFINITY,
        inverted: false,
    };
    let geometry = candle_geometry(
        &invalid_scale,
        &ohlc("100", "110", "90", "105"),
        f32::NAN,
        f32::INFINITY,
        f32::NEG_INFINITY,
    );

    for value in [
        geometry.body.left,
        geometry.body.right,
        geometry.body.top,
        geometry.body.bottom,
    ] {
        assert!(value.is_finite(), "{value} must be finite");
    }
    assert!(geometry.body.right - geometry.body.left >= 1.0);
    assert!(geometry.body.bottom - geometry.body.top >= 1.0);
    assert!(geometry.upper_wick.is_none());
    assert!(geometry.lower_wick.is_none());
}

#[test]
fn extreme_finite_x_and_negative_width_stay_finite_and_ordered() {
    let scale = PriceScale::from_range(90.0, 110.0, 0.0, 200.0);
    let geometry = candle_geometry(
        &scale,
        &ohlc("100", "105", "95", "100"),
        f32::MAX,
        -f32::MAX,
        f32::MAX,
    );

    assert!(geometry.body.left.is_finite());
    assert!(geometry.body.right.is_finite());
    assert!(geometry.body.top.is_finite());
    assert!(geometry.body.bottom.is_finite());
    assert!(geometry.body.left <= geometry.body.right);
    assert!(geometry.body.top <= geometry.body.bottom);
}

/// The defect this rule exists for: the old axis asked for a fixed six
/// labels however narrow the strip was. Six `HH:MM:SS` need some 300 px of
/// text, and the history strip stops having that once the live lane takes
/// its share — so they overlapped. The stride now comes out of pixels, and
/// a narrower chart simply gets fewer labels.
#[test]
fn a_narrow_chart_gets_fewer_labels_rather_than_overlapping_ones() {
    let label = 50.0; // an `HH:MM:SS` in monospace 10 px

    // Wide candles: one label every few bars.
    let wide = time_label_stride(40.0, label);
    // Narrow candles: the same pixel distance costs many more bars.
    let narrow = time_label_stride(4.0, label);
    assert!(
        narrow > wide,
        "thinner candles must space labels further apart in bars:              {wide} vs {narrow}"
    );

    // Whatever the candle width, neighbouring labels clear their own width.
    for candle in [0.5_f32, 1.0, 4.0, 13.0, 40.0, 120.0] {
        let gap = time_label_stride(candle, label) as f32 * candle;
        assert!(
            gap >= label + TIME_LABEL_MIN_GAP_PX,
            "candle {candle}: labels {gap} px apart cannot hold a {label} px label"
        );
    }
}

/// A stride of zero would be an infinite loop in the strip's own draw
/// loop, and a degenerate candle width is exactly what a chart with no
/// bars reports.
#[test]
fn the_stride_is_never_zero_however_degenerate_the_geometry() {
    for candle in [0.0_f32, -1.0, f32::NAN, f32::INFINITY] {
        assert!(time_label_stride(candle, 50.0) >= 1, "candle {candle}");
    }
    assert!(time_label_stride(10.0, f32::NAN) >= 1);
    assert!(time_label_stride(10.0, -5.0) >= 1);
}

/// Comfort is a floor on the spacing, never a cap: a chart zoomed so far in
/// that one bar is wider than a label still must not write one label per
/// bar, or the strip becomes a ribbon of numbers.
#[test]
fn very_wide_candles_still_leave_room_between_labels() {
    assert!(
        time_label_stride(60.0, 50.0) as f32 * 60.0 >= TIME_LABEL_SPACING_PX,
        "labels stay at least a comfortable distance apart"
    );
}

/// Seconds are dropped before labels are: a strip too narrow for two full
/// timestamps writes the same instants coarser rather than showing one
/// lonely label.
#[test]
fn a_strip_too_narrow_for_the_full_format_drops_the_seconds() {
    let measured = |format: TimeLabelFormat| match format {
        TimeLabelFormat::Full => 50.0,
        TimeLabelFormat::Short => 31.0,
    };
    assert_eq!(time_label_format(400.0, measured), TimeLabelFormat::Full);
    // 2 x (50 + 12) = 124: below that the full form stops fitting twice.
    assert_eq!(time_label_format(123.0, measured), TimeLabelFormat::Short);
    // Narrower than even the short form fits twice: it is still what gets
    // written, because a coarser instant is true and a blank axis is not.
    assert_eq!(time_label_format(10.0, measured), TimeLabelFormat::Short);
}

/// The pointer's chip follows the pointer but stays whole on the strip,
/// and a strip narrower than the chip starts it at its left edge: the
/// chip never begins past the strip, and is clipped at its right end.
#[test]
fn a_chip_stays_on_its_strip() {
    assert!((chip_centre(200.0, 100.0, 0.0, 400.0) - 200.0).abs() < 1e-6);
    assert!((chip_centre(10.0, 100.0, 0.0, 400.0) - 50.0).abs() < 1e-6);
    assert!((chip_centre(395.0, 100.0, 0.0, 400.0) - 350.0).abs() < 1e-6);
    // 60 px of strip for a 100 px chip: flush left, wherever the pointer.
    for at in [0.0_f32, 30.0, 59.0] {
        let centre = chip_centre(at, 100.0, 0.0, 60.0);
        assert!((centre - 50.0).abs() < 1e-6, "{at}: {centre}");
    }
}

/// A label is placed by its centre but occupies its width. Containing only
/// the centre let the label at the live end draw its right half over the
/// price gutter.
#[test]
fn a_label_must_fit_whole_not_just_its_centre() {
    assert!(label_fits(100.0, 50.0, 0.0, 200.0), "well inside");
    assert!(
        !label_fits(190.0, 50.0, 0.0, 200.0),
        "right half in the gutter"
    );
    assert!(
        !label_fits(10.0, 50.0, 0.0, 200.0),
        "left half off the strip"
    );
    assert!(label_fits(25.0, 50.0, 0.0, 200.0), "exactly flush is fine");
}

/// A pane that shows only the tape fits its axis to where the tape
/// traded and the last price, padded like the candles' fit, and nothing
/// else: the candles it no longer draws have no say in it.
#[test]
fn a_tape_only_window_is_the_tapes_range_padded() {
    let scale = tape_price_window(Some((995.0, 1_015.0)), Some(1_005.0), None, 0.0, 600.0, 0.0)
        .expect("a tape to fit");
    let (lo, hi) = scale.range();
    assert!((lo - 994.0).abs() < 1e-9, "{lo}");
    assert!((hi - 1_016.0).abs() < 1e-9, "{hi}");
    // The last price moving past the tape drags the axis with it.
    let (lo, hi) = tape_price_window(Some((995.0, 1_015.0)), Some(1_035.0), None, 0.0, 600.0, 0.0)
        .unwrap()
        .range();
    assert!(
        (lo - 993.0).abs() < 1e-9 && (hi - 1_037.0).abs() < 1e-9,
        "{lo} {hi}"
    );
    // No print on the tape: the last window holds still.
    let held = tape_price_window(None, Some(1_005.0), Some((900.0, 1_100.0)), 0.0, 600.0, 0.0)
        .unwrap()
        .range();
    assert_eq!(held, (900.0, 1_100.0));
    assert!(tape_price_window(None, None, None, 0.0, 600.0, 0.0).is_none());
}

#[test]
fn a_quiet_tape_keeps_a_new_last_price_inside_the_held_window() {
    for price in [850.0, 1_150.0] {
        let scale = tape_price_window(None, Some(price), Some((900.0, 1_100.0)), 0.0, 600.0, 0.0)
            .expect("the newest price gives the tape a scale");
        let (low, high) = scale.range();
        assert!(low < price && price < high, "{price} outside {low}..{high}");
    }
}

#[test]
fn the_tape_axis_holds_small_changes_inside_its_radius_safe_range() {
    // At this height, the prior 90..130 axis has 96..124 available for
    // factual prices after reserving 18 pixels for the extreme discs.
    let prior = (90.0, 130.0);
    let previous = PriceScale::from_range(prior.0, prior.1, 20.0, 140.0);
    for recent in [
        (100.0, 120.0),
        (100.5, 119.5),
        (101.0, 121.0),
        (102.9, 117.1),
    ] {
        let scale = tape_price_window(Some(recent), Some(110.0), Some(prior), 20.0, 140.0, 18.0)
            .expect("recent tape prices remain available");
        assert_eq!(
            scale.range(),
            prior,
            "small changes and expired extrema keep the axis still"
        );
        assert_eq!(
            scale.y(105.0),
            previous.y(105.0),
            "unchanged historical price stays on its row"
        );
    }
}

#[test]
fn the_tape_axis_refits_when_the_recent_span_halves_or_a_candle_axis_was_inherited() {
    // The prior useful span is 28 points; contraction to half of it
    // should release the spare space instead of keeping an ever wider axis.
    let contracted = tape_price_window(
        Some((103.0, 117.0)),
        Some(110.0),
        Some((90.0, 130.0)),
        20.0,
        140.0,
        18.0,
    )
    .unwrap();
    assert_eq!(contracted.range(), (100.0, 120.0));

    let inherited = tape_price_window(
        Some((995.0, 1_015.0)),
        Some(1_005.0),
        Some((400.0, 1_600.0)),
        0.0,
        600.0,
        0.0,
    )
    .unwrap();
    assert_eq!(
        inherited.range(),
        (994.0, 1_016.0),
        "a candle-wide range cannot make the tape tiny"
    );
}

#[test]
fn a_tape_axis_deadband_never_clips_a_forming_disc_at_either_boundary() {
    for last_price in [95.0, 125.0] {
        for recent in [Some((100.0, 120.0)), None] {
            let scale = tape_price_window(
                recent,
                Some(last_price),
                Some((90.0, 130.0)),
                20.0,
                140.0,
                18.0,
            )
            .unwrap();
            assert_ne!(
                scale.range(),
                (90.0, 130.0),
                "a price inside the outer bounds can still breach the safe margin"
            );
            for inverted in [false, true] {
                let y = scale.with_inverted(inverted).y(last_price);
                assert!(
                    y - 18.0 >= 20.0 - 1e-4 && y + 18.0 <= 140.0 + 1e-4,
                    "the factual forming price keeps its whole disc: {y}"
                );
            }
        }
    }
}

#[test]
fn ordinary_candle_autofit_does_not_inherit_the_tape_deadband() {
    let bars = [bar("100", "120")];
    let scale = price_window(&bars, None, None, Some((90.0, 130.0)), None, 20.0, 140.0).unwrap();
    assert_eq!(scale.range(), (99.0, 121.0));
}
