use crate::{Appearance, DARK, LIGHT, ResolvedTheme};
#[test]
fn missing_orderflow_fields_fall_back_and_alpha_rejection_is_atomic() {
    let dark = ResolvedTheme::default();
    let partial =
        ResolvedTheme::parse("version = 1\nname = 'Partial'\n[orderflow.colors]\nbuy = '#123456'")
            .unwrap();
    assert_eq!(partial.orderflow.buy, [18, 52, 86, 255]);
    assert_eq!(partial.orderflow.ramp, dark.orderflow.ramp);
    for key in [
        "buy",
        "sell",
        "consumption",
        "bubble_text",
        "bid_tint",
        "ask_tint",
    ] {
        let mut state = Appearance::default();
        state.apply(LIGHT).unwrap();
        let before = state.clone();
        let source =
            format!("version = 1\nname = 'Invalid'\n[orderflow.colors]\n{key} = '#12345680'");
        let error = state.apply(&source).unwrap_err();
        assert!(
            error
                .to_string()
                .contains(&format!("orderflow.colors.{key}"))
        );
        assert_eq!(state.resolved(), before.resolved());
        assert_eq!(state.revision(), before.revision());
    }
    let mut document = crate::ThemeDocument::parse(DARK).unwrap();
    document.orderflow.ramp.as_mut().unwrap()[4] = crate::ColorValue::Hex("#12345680".into());
    assert!(
        document
            .resolve()
            .unwrap_err()
            .to_string()
            .contains("orderflow.ramp[4]")
    );
    document.orderflow.ramp = None;
    document
        .orderflow
        .colors
        .insert("typo".into(), crate::ColorValue::Hex("#123456".into()));
    assert!(
        document
            .resolve()
            .unwrap_err()
            .to_string()
            .contains("orderflow.colors.typo")
    );
}

/// A saved snapshot's stops pass the theme's own rule: one that does not
/// start at 0, end at 1 or rise at every step is refused, where it would
/// otherwise divide the ramp by a zero-wide step.
#[test]
fn a_snapshot_with_stops_that_do_not_rise_is_refused() {
    let mut palette = ResolvedTheme::default().orderflow;
    assert!(palette.validate().is_ok());
    let legacy = crate::orderflow::LEGACY_RAMP_STOPS;
    let mut duplicate = legacy;
    duplicate[3] = duplicate[2];
    let mut late_start = legacy;
    late_start[0] = 10;
    let mut short_end = legacy;
    short_end[8] = 990;
    let mut falling = legacy;
    falling.swap(4, 5);
    for stops in [duplicate, late_start, short_end, falling] {
        palette.ramp_stops = stops;
        let error = palette.validate().unwrap_err();
        assert_eq!(error.field, "orderflow.ramp_stops", "{stops:?}");
    }
}
