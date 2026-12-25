use crate::HeatmapConfig;

#[test]
fn a_saved_fixed_scale_reads_as_the_visible_one_and_changes_only_the_tick_cache() {
    let old =
        "reference_quantity = 1.0\nmax_radius = 32.0\nlabel_min_radius = 8.0\nopacity = 0.9\n";
    let plain: super::TickBubbleStyle = toml::from_str(old).unwrap();
    let fixed = format!("reference_mode = \"fixed\"\n{old}");
    assert_eq!(toml::from_str::<super::TickBubbleStyle>(&fixed), Ok(plain));
    assert_eq!(plain.viewport_scale, None);
    // An earlier version reads a style without a mode as fixed.
    let written = toml::to_string(&plain).unwrap();
    assert!(written.contains("reference_mode = \"visible_max\""));
    assert!(!written.contains("viewport_scale"));
    let visible = super::TickBubbleStyle {
        reference_quantity: 4.0,
        ..plain
    };
    assert_eq!(
        toml::from_str::<super::TickBubbleStyle>(&toml::to_string(&visible).unwrap()).unwrap(),
        visible
    );
    assert_ne!(visible.fingerprint(), plain.fingerprint());
    let mut config = HeatmapConfig::default();
    config.volume_dots.tick_bubbles = Some(plain);
    let mut changed = config.clone();
    changed.volume_dots.tick_bubbles = Some(visible);
    assert!(config.same_tape_settings(&changed));
    assert!(config.same_tape_grouping(&changed));
    changed.bubbles.viewport_scale = Some(super::super::ViewportBubbleScale {
        x_units_per_pixel: 1.0,
        price_units_per_pixel: 1.0,
    });
    assert!(config.same_tape_settings(&changed));
    assert!(config.same_tape_grouping(&changed));
    changed.bubbles.size_reference_quantity = 8.0;
    assert_eq!(
        changed.volume_dots.tick_bubbles,
        Some(visible),
        "the Tape reference cannot change the candle policy"
    );
}

#[test]
fn a_lane_width_keeps_the_tape_grouping_and_a_zoom_does_not() {
    let config = HeatmapConfig::default();
    let mut wider = config.clone();
    wider.live_lane.width_share += 0.1;
    assert!(wider.same_tape_grouping(&config));
    assert!(
        !wider.same_tape_settings(&config),
        "the worker still hears it"
    );
    let mut zoomed = config.clone();
    zoomed.zoom_lane_window(2.0);
    assert!(!zoomed.same_tape_grouping(&config));
}

#[test]
fn every_native_tape_keeps_groups_across_window_changes() {
    let mut config = HeatmapConfig::default();
    config.live_lane.native_tape = true;
    config.volume_dots.enabled = true;
    for (stable_size, auto_full) in [(true, false), (false, false), (false, true)] {
        let mut native = config.clone();
        native.live_lane.stable_size = stable_size;
        native.volume_dots.auto_full = auto_full;
        let mut zoomed = native.clone();
        zoomed.zoom_lane_window(2.0);
        assert!(
            zoomed.same_tape_grouping(&native),
            "{stable_size} {auto_full}"
        );
        assert!(!zoomed.same_tape_settings(&native));
        zoomed.live_lane.window = crate::LaneWindow::Fixed { ms: 3_000 };
        assert!(zoomed.same_tape_grouping(&native));
        zoomed.bubbles.max_radius += 1.0;
        assert!(!zoomed.same_tape_grouping(&native), "a style regroups");
    }
    let mut ordinary = config.clone();
    ordinary.live_lane.native_tape = false;
    let mut changed = ordinary.clone();
    changed.zoom_lane_window(2.0);
    assert!(
        !changed.same_tape_grouping(&ordinary),
        "other lanes regroup"
    );
}

/// A style saved with the removed peak spheres switch on loads without them.
#[test]
fn a_saved_peak_spheres_switch_loads_as_off() {
    let plain = "reference_quantity = 1.0
zoom_regions = true
max_radius = 18.0
label_min_radius = 8.0
opacity = 0.9
";
    let read = |text: &str| toml::from_str::<super::TickBubbleStyle>(text).unwrap();
    let saved = read(&format!("peak_spheres = true\n{plain}"));
    assert_eq!(saved, read(plain));
    assert!(!toml::to_string(&saved).unwrap().contains("peak_spheres"));
}

/// A tuning changes only what it names, and an opacity out of range is
/// sanitized like a stored one.
#[test]
fn a_tuning_changes_only_what_it_names() {
    let mut style: super::TickBubbleStyle = toml::from_str(
        "reference_quantity = 1.0
max_radius = 18.0
label_min_radius = 8.0
opacity = 0.9
zoom_regions = true
",
    )
    .unwrap();
    style.sanitize();
    assert_eq!(super::TickTuning::default().apply(style), style);
    let tuned = super::TickTuning { opacity: Some(0.5) }.apply(style);
    assert!(tuned.zoom_regions);
    assert_eq!(tuned.opacity, 0.5);
    assert_eq!(super::TickTuning::worn(tuned).apply(style), tuned);
    let kept = super::TickTuning::default().or_worn(Some(tuned));
    assert_eq!(
        kept.opacity,
        Some(0.5),
        "an omitted field keeps what is worn"
    );
    let named = super::TickTuning { opacity: Some(0.6) }.or_worn(Some(tuned));
    assert_eq!(named.opacity, Some(0.6));
    let clear = super::TickTuning {
        opacity: Some(f32::NAN),
    }
    .apply(style);
    assert!(clear.opacity.is_finite());
}

/// Review #26: a reference that is not a positive number falls back to
/// a named value, never an inline literal.
#[test]
fn an_invalid_reference_falls_back_to_the_named_quantity() {
    for invalid in [f64::NAN, f64::INFINITY, 0.0, -1.0] {
        let mut style = super::TickBubbleStyle::at_least(invalid);
        style.sanitize();
        assert_eq!(style.reference_quantity, super::FALLBACK_REFERENCE_QUANTITY);
        assert_eq!(style.reference(), rust_decimal::Decimal::from(40));
    }
    assert_eq!(
        rust_decimal::prelude::FromPrimitive::from_f64(super::FALLBACK_REFERENCE_QUANTITY),
        Some(super::FALLBACK_REFERENCE),
        "the decimal fallback is the named quantity"
    );
}
