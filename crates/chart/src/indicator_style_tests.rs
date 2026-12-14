use super::*;
use quantick_indicators::{PlotId, PlotStyle};

fn spec() -> PlotSpec {
    PlotSpec {
        id: PlotId::new(0),
        title: "p0".to_owned(),
        style: PlotStyle::Line,
        base_color: Rgba8::opaque(0x26, 0xA6, 0x9A),
        width: 1.5,
        offset: 0,
        marker: None,
    }
}

/// Criterion 5 of this change, as a test: an untouched layer resolves to
/// exactly what the indicator declared, field for field. Everything the
/// renderer draws goes through `resolve`, so this is what makes "a chart
/// nobody styled looks like it did before" a fact rather than a hope.
#[test]
fn an_untouched_layer_draws_exactly_what_the_indicator_declared() {
    let style = StyleOverride::default();
    let resolved = style.resolve(0, &spec(), None);
    assert!(resolved.visible);
    assert_eq!(resolved.color, spec().base_color);
    assert!((resolved.width - spec().width).abs() < f32::EPSILON);
    assert!(style.is_default());
    // And a plot far past anything ever set resolves the same way.
    assert_eq!(style.resolve(7, &spec(), None), resolved);
}

#[test]
fn set_fields_win_and_the_rest_still_fall_through() {
    let mut style = StyleOverride::default();
    style.set(
        1,
        PlotOverride {
            color: Some(Rgba8::opaque(1, 2, 3)),
            ..PlotOverride::default()
        },
    );
    let resolved = style.resolve(1, &spec(), None);
    assert_eq!(resolved.color, Rgba8::opaque(1, 2, 3), "the override wins");
    assert!(
        (resolved.width - spec().width).abs() < f32::EPSILON,
        "an untouched field still falls through to the declaration"
    );
    assert!(resolved.visible);
    assert!(!style.is_default());

    // Plot 0 was never named and is untouched, even though 1 grew the Vec.
    assert!(style.get(0).is_default());
}

/// A theme ink fills in only where the trader set no colour, and an
/// indicator the theme does not name keeps its declaration.
#[test]
fn the_trader_colour_beats_the_theme_ink_which_beats_the_declaration() {
    let slate = Rgba8::opaque(0x2B, 0x36, 0x40);
    let ink = Some(slate);
    let mut style = StyleOverride::default();
    assert_eq!(style.resolve(0, &spec(), ink).color, slate);
    assert_eq!(style.resolve(0, &spec(), None).color, spec().base_color);
    style.set(
        0,
        PlotOverride {
            color: Some(Rgba8::opaque(1, 2, 3)),
            ..PlotOverride::default()
        },
    );
    assert_eq!(style.resolve(0, &spec(), ink).color, Rgba8::opaque(1, 2, 3));
}

#[test]
fn the_light_paper_inks_the_bundled_vwap_and_its_flow_pane_does_not() {
    let light = ResolvedTheme::parse(quantick_appearance::LIGHT).unwrap();
    let vwap = |theme: &ResolvedTheme| theme_ink(theme, "VWAP (cumulative)", "vwap");
    assert_eq!(vwap(&light), Some(Rgba8::opaque(0x2B, 0x36, 0x40)));
    assert_eq!(vwap(light.bookmap()), None);
    assert_eq!(vwap(ResolvedTheme::bundled_dark()), None);
    assert_eq!(theme_ink(&light, "VWAP (cumulative)", "p0"), None);
}

/// A width is a stroke the renderer hands to egui: a hand-edited state file
/// asking for zero (an invisible line the trader cannot find) or for two
/// hundred (a band over the whole chart) is clamped, not obeyed.
#[test]
fn widths_are_clamped_to_something_drawable() {
    let mut style = StyleOverride::default();
    for (asked, expected) in [(0.0, MIN_PLOT_WIDTH_PX), (900.0, MAX_PLOT_WIDTH_PX)] {
        style.set(
            0,
            PlotOverride {
                width: Some(asked),
                ..PlotOverride::default()
            },
        );
        let resolved = style.resolve(0, &spec(), None);
        assert!(
            (resolved.width - expected).abs() < f32::EPSILON,
            "{asked} px should clamp to {expected}"
        );
    }
}

#[test]
fn clearing_and_resetting_return_the_layer_to_absent() {
    let mut style = StyleOverride::default();
    style.set(
        2,
        PlotOverride {
            visible: Some(false),
            ..PlotOverride::default()
        },
    );
    assert_eq!(style.plots().len(), 3, "the layer grew to reach plot 2");

    style.set(2, PlotOverride::default());
    assert!(
        style.plots().is_empty(),
        "an override taken back leaves no trailing nulls to persist"
    );

    style.set(
        0,
        PlotOverride {
            width: Some(3.0),
            ..PlotOverride::default()
        },
    );
    style.clear();
    assert!(style.is_default() && style.plots().is_empty());
}
