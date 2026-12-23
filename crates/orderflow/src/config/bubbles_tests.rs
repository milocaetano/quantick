use super::*;
use crate::config::HeatmapConfig;

#[test]
fn the_default_radii_are_rungs_of_one_golden_ladder() {
    let bubbles = BubbleStyle::default();
    // The rungs really are successive powers of φ, not four numbers that
    // merely look related.
    for (power, inverse) in [
        (1, INV_PHI),
        (2, INV_PHI_2),
        (3, INV_PHI_3),
        (4, INV_PHI_3 / PHI),
    ] {
        assert!(
            (inverse * PHI.powi(power) - 1.0).abs() < 1e-5,
            "1/φ^{power} = {inverse} is not the reciprocal of φ^{power}"
        );
    }
    // The defaults are those rungs rounded to the precision the presets
    // file stores, so the tolerance is that rounding step and nothing
    // looser: this is what stops a literal from quietly becoming a number
    // nobody can derive.
    let tolerance = 0.5 * 10_f32.powi(-SERIALIZED_FLOAT_PLACES);
    for (label, actual, expected) in [
        (
            "min radius",
            bubbles.min_radius,
            bubbles.max_radius * INV_PHI_3 / PHI,
        ),
        (
            "detail radius",
            bubbles.detail_min_radius,
            bubbles.max_radius * INV_PHI_3,
        ),
        (
            "readable radius",
            bubbles.readable_min_radius,
            bubbles.max_radius * INV_PHI_2,
        ),
    ] {
        assert!(
            (actual - expected).abs() <= tolerance,
            "{label} {actual} is not the φ rung {expected} at file precision"
        );
    }
    assert!(bubbles.min_radius < bubbles.detail_min_radius);
    assert!(bubbles.detail_min_radius < bubbles.readable_min_radius);
    assert!(bubbles.readable_min_radius < bubbles.max_radius);
}

/// Every mark setting the crown replaced is read and left out: a preset that
/// still carries them loads with the rest of its values.
#[test]
fn a_preset_with_the_removed_marks_still_loads_without_them() {
    let old = "
            min_radius = 2.0
            max_radius = 15.0
            show_consumption_front = true
            consumption_mark = \"front\"
            front_width = 3.0
            front_length_scale = 2.1
            hollow_small_buys = true
            show_impact_ring = true
            impact_ring_width = 2.0
            trail_length = 22.0
            trail_opacity = 0.5
            trail_color = [1, 2, 3]
        ";
    let style: BubbleStyle = toml::from_str(old).expect("an old preset still parses");
    let plain = BubbleStyle {
        min_radius: 2.0,
        max_radius: 15.0,
        ..BubbleStyle::default()
    };
    assert_eq!(style, plain, "its own values survive, the marks do not");
    assert_eq!(
        style.viewport_scale, None,
        "old presets retain their size policy"
    );
}

#[test]
fn viewport_scale_round_trips_without_rewriting_legacy_presets() {
    let mut style = BubbleStyle::default();
    let old = toml::to_string(&style).unwrap();
    assert!(!old.contains("viewport_scale"));
    style.viewport_scale = Some(super::super::ViewportBubbleScale {
        x_units_per_pixel: 200.0,
        price_units_per_pixel: 1.0,
    });
    let encoded = toml::to_string(&style).unwrap();
    assert_eq!(toml::from_str::<BubbleStyle>(&encoded).unwrap(), style);
    style.viewport_scale.as_mut().unwrap().price_units_per_pixel = 0.0;
    style.sanitize();
    assert_eq!(style.viewport_scale, None);
    assert_eq!(toml::to_string(&style).unwrap(), old);
}

#[test]
fn sphere_fields_sanitize_and_round_trip_through_toml() {
    let mut style = BubbleStyle {
        render_mode: BubbleRenderMode::Sphere,
        sphere_shading: f32::NAN,
        sphere_highlight: 7.0,
        ..BubbleStyle::default()
    };
    style.sanitize();
    assert_eq!(style.render_mode, BubbleRenderMode::Sphere);
    assert_eq!(style.sphere_shading, DEFAULT_SPHERE_SHADING);
    assert_eq!(style.sphere_highlight, 1.0);

    let text = toml::to_string(&style).expect("serialize");
    assert!(text.contains("render_mode = \"sphere\""));
    let parsed: BubbleStyle = toml::from_str(&text).expect("parse");
    assert_eq!(parsed, style);

    // A presets file that predates the mode adopts the shipped default,
    // which is now the shaded sphere: it is what keeps piled bubbles
    // countable where their rims coincide.
    let old: BubbleStyle = toml::from_str("max_radius = 30.0").expect("parse old file");
    assert_eq!(old.render_mode, BubbleRenderMode::Sphere);
    assert_eq!(old.max_radius, 30.0);
}

#[test]
fn bubble_style_sanitizes_invalid_geometry() {
    let mut style = BubbleStyle {
        min_radius: f32::NAN,
        max_radius: -3.0,
        opacity: 12.0,
        side_offset: -5.0,
        min_quantity: -1.0,
        size_reference_quantity: 0.0,
        ..BubbleStyle::default()
    };
    style.sanitize();
    assert_eq!(style.min_radius, DEFAULT_BUBBLE_MIN_RADIUS);
    assert!(style.max_radius >= style.min_radius);
    assert_eq!(style.opacity, 1.0);
    assert_eq!(style.side_offset, 0.0);
    assert_eq!(style.min_quantity, 0.0);
    assert_eq!(style.size_reference_quantity, 100.0);
}

#[test]
fn bubble_style_round_trips_through_toml() {
    // Presets are stored as TOML, so an unserializable field (a bare
    // `None`, say) would break saving at runtime instead of at build time.
    let style = BubbleStyle {
        buy_color: Some([1, 2, 3]),
        size_reference: BubbleSizeReference::Fixed,
        min_quantity: 2.5,
        ..BubbleStyle::default()
    };
    let text = toml::to_string(&style).expect("serialize");
    let parsed: BubbleStyle = toml::from_str(&text).expect("parse");
    assert_eq!(parsed, style);
    assert!(!text.contains("sell_color"), "absent overrides stay absent");

    // A partial document keeps every untouched field at its default.
    let partial: BubbleStyle = toml::from_str("max_radius = 30.0").expect("parse partial");
    assert_eq!(partial.max_radius, 30.0);
    assert_eq!(partial.min_radius, BubbleStyle::default().min_radius);
}

#[test]
fn bubble_defaults_separate_the_two_sides_and_stay_bounded() {
    let bubbles = HeatmapConfig::default().bubbles;
    assert!(bubbles.max_radius > bubbles.min_radius);
    assert!(
        bubbles.side_offset > 0.0,
        "buy and sell must not stack on the same row by default"
    );
    assert_eq!(bubbles.size_reference, BubbleSizeReference::VisibleP99);
    assert_eq!(bubbles.min_quantity, 0.0, "nothing is hidden by default");
    assert!(bubbles.display_floor().shows(Decimal::ZERO));
    assert_eq!(bubbles.render_mode, BubbleRenderMode::Sphere);
    assert!((0.0..=1.0).contains(&bubbles.sphere_shading));
    assert!((0.0..=1.0).contains(&bubbles.sphere_highlight));
}

/// Area, not radius, follows the normalized quantity above the floor.
#[test]
fn bubble_area_above_the_floor_tracks_normalized_quantity() {
    let area = |size| bubble_radius(size, 3.0, 13.0).powi(2) - 9.0;
    assert!((area(0.5) / area(1.0) - 0.25).abs() < 1e-5);
}

/// The nudge names a book side: buys toward the ask, sells toward the
/// bid, equal and opposite, and mirrored on an upside-down chart.
#[test]
fn the_side_nudge_is_equal_opposite_and_mirrors_upside_down() {
    assert_eq!(side_offset_y(AggressorSide::Buy, 4.0, false), -4.0);
    assert_eq!(side_offset_y(AggressorSide::Sell, 4.0, false), 4.0);
    assert_eq!(side_offset_y(AggressorSide::Buy, 0.0, false), 0.0);
    assert_eq!(side_offset_y(AggressorSide::Buy, 4.0, true), 4.0);
    assert_eq!(side_offset_y(AggressorSide::Sell, 4.0, true), -4.0);
}

/// A print at the dust threshold is drawn exactly on the readability
/// floor; with no reference, or no floor above the minimum, nothing is dust.
#[test]
fn the_dust_threshold_lands_on_the_readability_floor() {
    use rust_decimal::prelude::ToPrimitive as _;
    let style = BubbleStyle::default();
    let reference = Decimal::from(400);
    let dust = style
        .dust_quantity(reference)
        .expect("a floor above the minimum");
    let size = (dust / reference).to_f32().unwrap().sqrt();
    let radius = bubble_radius(size, style.min_radius, style.max_radius);
    assert!(
        (radius - style.readable_min_radius).abs() < 1e-3,
        "{radius}"
    );
    assert_eq!(style.dust_quantity(Decimal::ZERO), None);
    let flat = BubbleStyle {
        readable_min_radius: 0.0,
        ..BubbleStyle::default()
    };
    assert_eq!(flat.dust_quantity(reference), None);
}
