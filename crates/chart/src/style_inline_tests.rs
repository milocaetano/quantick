use super::*;

#[test]
fn reset_returns_to_the_style_the_window_opened_on() {
    let opened = ChartStyle::default();
    let mut edit = StyleEdit::default();
    assert_eq!(edit.reset(&opened), None, "no sitting, nothing to reset");
    edit.begin(opened);
    let mut moved = opened;
    moved.candles = CandlePreset::Classic.style();
    moved.canvas.grid_enabled = false;
    // A later begin in the same sitting does not move the starting point.
    edit.begin(moved);
    assert_eq!(edit.reset(&moved), Some(opened));
    assert_eq!(edit.reset(&opened), None, "already there");
    edit.end();
    assert_eq!(edit.reset(&moved), None, "a closed window forgets");
}

#[test]
fn a_built_in_preset_is_found_by_label_or_log_value() {
    for preset in CandlePreset::ALL {
        assert_eq!(CandlePreset::from_name(preset.label()), Some(preset));
        assert_eq!(CandlePreset::from_name(preset.log_value()), Some(preset));
    }
    assert_eq!(
        CandlePreset::from_name(" GLASS "),
        Some(CandlePreset::Glass)
    );
    assert_eq!(CandlePreset::from_name("mine"), None);
}

#[test]
fn a_premultiplied_colour_carries_its_bytes_untouched() {
    assert_eq!(
        PremultipliedRgba::from_rgb(138, 180, 248).to_array(),
        [138, 180, 248, 255]
    );
    let translucent = [27, 117, 162, 128];
    assert_eq!(
        PremultipliedRgba::from_premultiplied(translucent).to_array(),
        translucent
    );
}

fn alpha(opacity: f32) -> u8 {
    (opacity * 255.0).round() as u8
}

#[test]
fn default_chart_uses_order_flow_candles_and_dark_canvas() {
    let style = ChartStyle::default();
    assert_eq!(style.candles, CandlePreset::OrderFlow.style());
    assert_eq!(
        CandlePreset::detect(&style.candles),
        Some(CandlePreset::OrderFlow)
    );
    assert_eq!(style.canvas.background_rgba(), [19, 23, 34, 255]);
    assert_eq!(style.canvas.grid_rgba(), Some([35, 41, 54, alpha(0.65)]));
}

#[test]
fn preset_metadata_and_order_are_stable() {
    assert_eq!(
        CandlePreset::ALL,
        [
            CandlePreset::OrderFlow,
            CandlePreset::Glass,
            CandlePreset::OutlineOnly,
            CandlePreset::Classic
        ]
    );
    assert_eq!(CandlePreset::OrderFlow.label(), "Order flow");
    assert_eq!(CandlePreset::Glass.log_value(), "glass");
    assert_eq!(CandlePreset::OutlineOnly.log_value(), "outline_only");
    assert_eq!(CandlePreset::Classic.label(), "Classic");
    assert_eq!(CandlePreset::default(), CandlePreset::OrderFlow);
}

#[test]
fn every_preset_is_detected_and_customization_is_not() {
    for preset in CandlePreset::ALL {
        let style = preset.style();
        assert_eq!(CandlePreset::detect(&style), Some(preset));
    }

    let mut custom = CandlePreset::Glass.style();
    custom.outline_width += 0.1;
    assert_eq!(CandlePreset::detect(&custom), None);
}

#[test]
fn preset_fill_levels_match_their_visual_intent() {
    let order_flow = CandlePreset::OrderFlow.style();
    let glass = CandlePreset::Glass.style();
    let outline = CandlePreset::OutlineOnly.style();
    let classic = CandlePreset::Classic.style();

    assert!((0.18..=0.22).contains(&order_flow.fill_opacity));
    assert!((glass.fill_opacity - 0.35).abs() < f32::EPSILON);
    assert_eq!(outline.body_mode, CandleBodyMode::OutlineOnly);
    assert_eq!(outline.resolved(true, false).fill, None);
    assert!((classic.fill_opacity - 1.0).abs() < f32::EPSILON);
    assert!(order_flow.outline_opacity > order_flow.fill_opacity);
}

#[test]
fn direction_selects_independent_fill_outline_and_matching_wick_rgb() {
    let style = CandleStyle {
        bull_fill: [1, 2, 3],
        bear_fill: [4, 5, 6],
        bull_outline: [7, 8, 9],
        bear_outline: [10, 11, 12],
        fill_opacity: 1.0,
        outline_opacity: 1.0,
        wick_opacity: 1.0,
        ..CandleStyle::default()
    };

    let bull = style.resolved(true, false);
    assert_eq!(bull.fill, Some([1, 2, 3, 255]));
    assert_eq!(bull.outline, [7, 8, 9, 255]);
    assert_eq!(bull.wick, Some([7, 8, 9, 255]));

    let bear = style.resolved(false, false);
    assert_eq!(bear.fill, Some([4, 5, 6, 255]));
    assert_eq!(bear.outline, [10, 11, 12, 255]);
    assert_eq!(bear.wick, Some([10, 11, 12, 255]));
}

#[test]
fn outline_only_omits_fill_but_preserves_contour() {
    let style = CandleStyle {
        body_mode: CandleBodyMode::OutlineOnly,
        fill_opacity: 1.0,
        bull_outline: [21, 22, 23],
        outline_opacity: 0.5,
        ..CandleStyle::default()
    };
    let paint = style.resolved(true, false);
    assert_eq!(paint.fill, None);
    assert_eq!(paint.outline, [21, 22, 23, alpha(0.5)]);
}

#[test]
fn custom_wick_and_hidden_wick_are_resolved_without_affecting_outline() {
    let mut style = CandleStyle {
        wick_color_mode: WickColorMode::Custom,
        wick: [40, 41, 42],
        wick_opacity: 0.4,
        ..CandleStyle::default()
    };
    let visible = style.resolved(true, false);
    assert_eq!(visible.wick, Some([40, 41, 42, alpha(0.4)]));
    assert_eq!(
        &visible.outline[..3],
        &style.bull_outline,
        "custom wick must not change the contour"
    );

    style.show_wicks = false;
    assert_eq!(style.resolved(true, false).wick, None);
}

#[test]
fn forming_opacity_multiplies_every_alpha_without_changing_rgb() {
    let style = CandleStyle {
        bull_fill: [1, 2, 3],
        bull_outline: [4, 5, 6],
        wick_color_mode: WickColorMode::Custom,
        wick: [7, 8, 9],
        fill_opacity: 0.8,
        outline_opacity: 0.6,
        wick_opacity: 0.4,
        forming_opacity: 0.5,
        ..CandleStyle::default()
    };

    let closed = style.resolved(true, false);
    let forming = style.resolved(true, true);
    assert_eq!(closed.fill, Some([1, 2, 3, alpha(0.8)]));
    assert_eq!(closed.outline, [4, 5, 6, alpha(0.6)]);
    assert_eq!(closed.wick, Some([7, 8, 9, alpha(0.4)]));
    assert_eq!(forming.fill, Some([1, 2, 3, alpha(0.4)]));
    assert_eq!(forming.outline, [4, 5, 6, alpha(0.3)]);
    assert_eq!(forming.wick, Some([7, 8, 9, alpha(0.2)]));
}

#[test]
fn opacity_inputs_clamp_nan_and_infinities_while_preserving_rgb() {
    let style = CandleStyle {
        bull_fill: [1, 2, 3],
        bull_outline: [4, 5, 6],
        wick_color_mode: WickColorMode::Custom,
        wick: [7, 8, 9],
        fill_opacity: f32::NAN,
        outline_opacity: f32::INFINITY,
        wick_opacity: f32::NEG_INFINITY,
        forming_opacity: f32::NAN,
        ..CandleStyle::default()
    };

    let closed = style.resolved(true, false);
    assert_eq!(closed.fill, Some([1, 2, 3, alpha(0.20)]));
    assert_eq!(closed.outline, [4, 5, 6, 255]);
    assert_eq!(closed.wick, Some([7, 8, 9, 0]));

    let forming = style.resolved(true, true);
    assert_eq!(&forming.fill.unwrap()[..3], &[1, 2, 3]);
    assert_eq!(&forming.outline[..3], &[4, 5, 6]);
    assert_eq!(&forming.wick.unwrap()[..3], &[7, 8, 9]);
    assert!(forming.fill.unwrap()[3] < 255);
}

#[test]
fn nan_opacities_fall_back_to_order_flow_safe_visibility() {
    let style = CandleStyle {
        fill_opacity: f32::NAN,
        outline_opacity: f32::NAN,
        wick_opacity: f32::NAN,
        forming_opacity: 1.0,
        ..CandleStyle::default()
    };
    let paint = style.resolved(true, false);
    assert_eq!(paint.fill.unwrap()[3], alpha(0.20));
    assert_eq!(paint.outline[3], alpha(0.96));
    assert_eq!(paint.wick.unwrap()[3], alpha(0.90));
}

#[test]
fn geometric_inputs_are_always_finite_and_bounded() {
    let lower = CandleStyle {
        outline_width: f32::NEG_INFINITY,
        wick_width: -100.0,
        body_width_frac: f32::NEG_INFINITY,
        corner_radius: -10.0,
        min_body_height: f32::NEG_INFINITY,
        ..CandleStyle::default()
    }
    .resolved(true, false);
    assert_eq!(lower.outline_width, MIN_LINE_WIDTH);
    assert_eq!(lower.wick_width, MIN_LINE_WIDTH);
    assert_eq!(lower.corner_radius, 0.0);
    assert_eq!(lower.min_body_height, MIN_BODY_HEIGHT);
    assert_eq!(
        CandleStyle {
            body_width_frac: f32::NEG_INFINITY,
            ..CandleStyle::default()
        }
        .clamped_width_frac(),
        MIN_BODY_WIDTH_FRAC
    );

    let upper = CandleStyle {
        outline_width: f32::INFINITY,
        wick_width: 100.0,
        body_width_frac: f32::INFINITY,
        corner_radius: f32::INFINITY,
        min_body_height: 100.0,
        ..CandleStyle::default()
    }
    .resolved(false, false);
    assert_eq!(upper.outline_width, MAX_LINE_WIDTH);
    assert_eq!(upper.wick_width, MAX_LINE_WIDTH);
    assert_eq!(upper.corner_radius, MAX_CORNER_RADIUS);
    assert_eq!(upper.min_body_height, MAX_BODY_HEIGHT);
    assert_eq!(
        CandleStyle {
            body_width_frac: f32::INFINITY,
            ..CandleStyle::default()
        }
        .clamped_width_frac(),
        MAX_BODY_WIDTH_FRAC
    );

    let nan = CandleStyle {
        outline_width: f32::NAN,
        wick_width: f32::NAN,
        body_width_frac: f32::NAN,
        corner_radius: f32::NAN,
        min_body_height: f32::NAN,
        ..CandleStyle::default()
    }
    .resolved(true, false);
    for value in [
        nan.outline_width,
        nan.wick_width,
        nan.corner_radius,
        nan.min_body_height,
    ] {
        assert!(value.is_finite());
    }
    assert_eq!(nan.outline_width, 1.0);
    assert_eq!(nan.wick_width, 1.0);
    assert_eq!(nan.corner_radius, 0.0);
    assert_eq!(nan.min_body_height, MIN_BODY_HEIGHT);
    assert_eq!(
        CandleStyle {
            body_width_frac: f32::NAN,
            ..CandleStyle::default()
        }
        .clamped_width_frac(),
        0.70
    );
}

#[test]
fn canvas_enabled_flags_and_grid_alpha_are_resolved() {
    let canvas = CanvasStyle {
        background_enabled: false,
        background: [1, 2, 3],
        grid_enabled: true,
        time_grid_enabled: false,
        grid: [4, 5, 6],
        grid_opacity: 0.25,
    };
    assert_eq!(canvas.background_rgba(), [0, 0, 0, 0]);
    assert_eq!(canvas.grid_rgba(), Some([4, 5, 6, alpha(0.25)]));
    assert_eq!(canvas.time_grid_rgba(), None);

    let hidden_grid = CanvasStyle {
        background_enabled: true,
        grid_enabled: false,
        ..canvas
    };
    assert_eq!(hidden_grid.background_rgba(), [1, 2, 3, 255]);
    assert_eq!(hidden_grid.grid_rgba(), None);
}

#[test]
fn the_two_grid_directions_switch_apart_and_share_one_paint() {
    let price_only = CanvasStyle::default();
    assert!(price_only.grid_rgba().is_some());
    assert_eq!(price_only.time_grid_rgba(), None);
    let time_only = CanvasStyle {
        grid_enabled: false,
        time_grid_enabled: true,
        ..price_only
    };
    assert_eq!(time_only.grid_rgba(), None);
    assert_eq!(time_only.time_grid_rgba(), price_only.grid_rgba());
}

#[test]
fn canvas_grid_alpha_clamps_invalid_values() {
    let positive = CanvasStyle {
        grid_opacity: f32::INFINITY,
        ..CanvasStyle::default()
    };
    assert_eq!(positive.grid_rgba().unwrap()[3], 255);

    let negative = CanvasStyle {
        grid_opacity: f32::NEG_INFINITY,
        ..CanvasStyle::default()
    };
    assert_eq!(negative.grid_rgba().unwrap()[3], 0);

    let nan = CanvasStyle {
        grid_opacity: f32::NAN,
        ..CanvasStyle::default()
    };
    assert_eq!(nan.grid_rgba().unwrap()[3], alpha(0.65));
}

/// The two rules divide the zoom range between them: the proportion shapes
/// the chart while the slots are wide, the gap takes over once a proportion
/// of the slot stops being a visible amount of screen.
#[test]
fn the_gap_takes_over_from_the_proportion_as_the_candles_narrow() {
    let style = CandleStyle::default(); // 0.72 of the slot, 2 px gap
    // Default zoom: 8 px slots. The proportion is the tighter rule and the
    // look a trader already knows is untouched.
    assert!((style.body_half_width(8.0) - 8.0 * 0.72 / 2.0).abs() < 0.001);
    // 4 px slots: 0.72 would leave 1.1 px of air, which antialiasing eats.
    // The gap binds instead — 2 px of body, 2 px of air.
    assert!((style.body_half_width(4.0) - 1.0).abs() < 0.001);
    // 2 px slots: nothing is left for a gap, so the body holds its floor
    // rather than vanishing.
    assert!((style.body_half_width(2.0) - MIN_BODY_WIDTH_PX / 2.0).abs() < 0.001);
}

/// The gap is a preference, not a law: asking for none brings back the
/// dense look, where a body is exactly its share of the slot.
#[test]
fn a_zero_gap_leaves_the_proportion_alone() {
    let dense = CandleStyle {
        gap_px: 0.0,
        ..CandleStyle::default()
    };
    for slot in [4.0_f32, 8.0, 24.0, 160.0] {
        let expected = (slot * 0.72).max(MIN_BODY_WIDTH_PX) / 2.0;
        assert!(
            (dense.body_half_width(slot) - expected).abs() < 0.001,
            "slot {slot}"
        );
    }
}

/// Every preset ships the same gap: it is a legibility floor, not a look,
/// and a preset that dropped it would read as broken at the zoom this
/// exists for.
#[test]
fn every_preset_keeps_the_default_gap() {
    for preset in CandlePreset::ALL {
        assert!(
            (preset.style().clamped_gap_px() - DEFAULT_CANDLE_GAP).abs() < f32::EPSILON,
            "{preset:?}"
        );
    }
}

#[test]
fn no_bar_paint_is_exactly_the_unpainted_candle() {
    // The default-preserving half of the feature: a chart where nothing
    // paints must draw byte-for-byte what it drew before the channel
    // existed.
    for preset in CandlePreset::ALL {
        let style = preset.style();
        for up in [true, false] {
            for forming in [true, false] {
                assert_eq!(
                    style.resolved_painted(up, forming, None),
                    style.resolved(up, forming),
                    "{preset:?} up={up} forming={forming}"
                );
            }
        }
    }
}

#[test]
fn a_hostile_gap_still_draws_a_candle() {
    for gap in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY, -10.0, 1_000.0] {
        let style = CandleStyle {
            gap_px: gap,
            ..CandleStyle::default()
        };
        let half = style.body_half_width(8.0);
        assert!(
            (MIN_BODY_WIDTH_PX / 2.0..=8.0).contains(&half),
            "gap {gap}: half = {half}"
        );
    }
    // A slot that is not a number cannot be divided up, and the candle
    // falls back to its floor rather than to a NaN rectangle.
    for slot in [f32::NAN, f32::INFINITY, -4.0] {
        assert!(
            (CandleStyle::default().body_half_width(slot) - MIN_BODY_WIDTH_PX / 2.0).abs() < 0.001,
            "slot {slot}"
        );
    }
}

#[test]
fn bar_paint_replaces_the_colour_and_keeps_the_geometry() {
    let style = CandlePreset::Classic.style();
    let plain = style.resolved(true, false);
    let painted = style.resolved_painted(true, false, Some([10, 20, 30, 255]));

    assert_eq!(painted.fill.unwrap()[..3], [10, 20, 30]);
    assert_eq!(painted.outline[..3], [10, 20, 30]);
    assert_eq!(painted.wick.unwrap()[..3], [10, 20, 30]);
    assert_eq!(
        (
            painted.outline_width,
            painted.wick_width,
            painted.corner_radius,
            painted.min_body_height
        ),
        (
            plain.outline_width,
            plain.wick_width,
            plain.corner_radius,
            plain.min_body_height
        ),
        "an indicator says which colour, never how thick"
    );
}

#[test]
fn an_opaque_paint_still_respects_the_traders_opacity() {
    // OrderFlow keeps bodies at 20% so the heatmap shows through. A
    // painted candle must not become the one solid block on the chart.
    let style = CandlePreset::OrderFlow.style();
    let plain = style.resolved(true, false);
    let painted = style.resolved_painted(true, false, Some([10, 20, 30, 255]));
    assert_eq!(painted.fill.unwrap()[3], plain.fill.unwrap()[3]);
    assert_eq!(painted.outline[3], plain.outline[3]);
}

#[test]
fn a_translucent_paint_dims_further_and_never_brightens() {
    let style = CandlePreset::Classic.style();
    let plain = style.resolved(true, false);
    let half = style.resolved_painted(true, false, Some([10, 20, 30, 128]));
    assert!(
        half.fill.unwrap()[3] < plain.fill.unwrap()[3],
        "color.new(c, 50) asks for a fainter candle and gets one"
    );

    let invisible = style.resolved_painted(true, false, Some([10, 20, 30, 0]));
    assert_eq!(invisible.fill.unwrap()[3], 0);
    assert_eq!(invisible.outline[3], 0);
}

#[test]
fn an_outline_only_candle_stays_outline_only_when_painted() {
    let style = CandlePreset::OutlineOnly.style();
    let painted = style.resolved_painted(true, false, Some([10, 20, 30, 255]));
    assert!(
        painted.fill.is_none(),
        "the body mode is the trader's choice, not the indicator's"
    );
    assert_eq!(painted.outline[..3], [10, 20, 30]);
}

#[test]
fn a_forming_painted_candle_keeps_its_dimming() {
    let style = CandlePreset::Classic.style();
    let paint = Some([10, 20, 30, 255]);
    let closed = style.resolved_painted(true, false, paint);
    let forming = style.resolved_painted(true, true, paint);
    assert!(
        forming.outline[3] < closed.outline[3],
        "a forming bar reads as unfinished whatever colour it wears"
    );
}
