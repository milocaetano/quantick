use crate::HeatmapConfig;

#[test]
fn saved_tick_styles_default_to_fixed_and_mode_changes_only_the_tick_cache() {
    let old =
        "reference_quantity = 1.0\nmax_radius = 32.0\nlabel_min_radius = 8.0\nopacity = 0.9\n";
    let fixed: super::TickBubbleStyle = toml::from_str(old).unwrap();
    assert_eq!(fixed.reference_mode, super::TickReferenceMode::Fixed);
    assert_eq!(fixed.viewport_scale, None);
    assert!(!toml::to_string(&fixed).unwrap().contains("reference_mode"));
    assert!(!toml::to_string(&fixed).unwrap().contains("viewport_scale"));
    assert_eq!(fixed.peak_spheres, None, "a saved style without the key");
    assert!(!fixed.peaks());
    assert!(!toml::to_string(&fixed).unwrap().contains("peak_spheres"));
    let unticked = super::TickBubbleStyle {
        peak_spheres: Some(false),
        ..fixed
    };
    assert!(
        toml::to_string(&unticked)
            .unwrap()
            .contains("peak_spheres = false")
    );
    assert_eq!(unticked.fingerprint(), fixed.fingerprint(), "both draw off");
    let peaks = super::TickBubbleStyle {
        peak_spheres: Some(true),
        ..fixed
    };
    assert_eq!(peaks.bubbles(), fixed.bubbles(), "one radius for both");
    assert_eq!(
        toml::from_str::<super::TickBubbleStyle>(&toml::to_string(&peaks).unwrap()).unwrap(),
        peaks
    );
    assert_ne!(peaks.fingerprint(), fixed.fingerprint());
    let visible = super::TickBubbleStyle {
        reference_mode: super::TickReferenceMode::VisibleMax,
        ..fixed
    };
    assert_eq!(
        toml::from_str::<super::TickBubbleStyle>(&toml::to_string(&visible).unwrap()).unwrap(),
        visible
    );
    assert_ne!(visible.fingerprint(), fixed.fingerprint());
    let mut config = HeatmapConfig::default();
    config.volume_dots.tick_bubbles = Some(fixed);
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
    let tuned = super::TickTuning {
        peak_spheres: Some(true),
        opacity: Some(0.5),
    }
    .apply(style);
    assert!(tuned.peaks() && tuned.zoom_regions);
    assert_eq!(tuned.opacity, 0.5);
    assert_eq!(super::TickTuning::worn(tuned).apply(style), tuned);
    let worn = super::TickBubbleStyle {
        peak_spheres: Some(false),
        ..tuned
    };
    let kept = super::TickTuning {
        opacity: Some(0.6),
        ..Default::default()
    }
    .or_worn(Some(worn));
    assert_eq!(
        kept.peak_spheres,
        Some(false),
        "an omitted field keeps what is worn"
    );
    assert_eq!(kept.opacity, Some(0.6));
    let clear = super::TickTuning {
        opacity: Some(f32::NAN),
        ..Default::default()
    }
    .apply(style);
    assert!(clear.opacity.is_finite());
}

/// Review #26: a reference that is not a positive number falls back to
/// a named value, never an inline literal.
#[test]
fn an_invalid_reference_falls_back_to_the_named_quantity() {
    for invalid in [f64::NAN, f64::INFINITY, 0.0, -1.0] {
        let mut style = super::TickBubbleStyle::fixed(invalid);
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
