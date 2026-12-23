use super::*;
use crate::pane::{Intent, update};
#[test]
fn a_strip_double_click_survives_the_geometry_change_and_is_spent() {
    let mut model = Model::default();
    assert_eq!(
        update(
            &mut model,
            Intent::Indicator(IndicatorGesture::Disclosure {
                slot: 7,
                clicked: true,
                double_clicked: false,
                collapsed: true,
                minimum_height: 80.0,
            })
        ),
        [Effect::IndicatorSizing {
            slot: 7,
            sizing: Sizing::Manual(80.0)
        }]
    );
    assert!(
        update(
            &mut model,
            Intent::Indicator(IndicatorGesture::Disclosure {
                slot: 7,
                clicked: true,
                double_clicked: true,
                collapsed: false,
                minimum_height: 80.0,
            })
        )
        .is_empty()
    );
    assert_eq!(model.take_asks(), [PaneAsk::IndicatorSettings(7)]);
    assert_eq!(model.strip_expanded, None);
    assert_eq!(
        update(
            &mut model,
            Intent::Indicator(IndicatorGesture::Disclosure {
                slot: 7,
                clicked: true,
                double_clicked: false,
                collapsed: false,
                minimum_height: 80.0,
            })
        ),
        [Effect::IndicatorSizing {
            slot: 7,
            sizing: Sizing::Collapsed
        }]
    );
}
#[test]
fn one_wheel_travel_of_scroll_zoom_px_doubles_and_its_reverse_halves() {
    use crate::constants::SCROLL_ZOOM_PX;
    assert!((wheel_zoom(0.0) - 1.0).abs() < f32::EPSILON, "no scroll");
    assert!(
        (wheel_zoom(SCROLL_ZOOM_PX) - 2.0).abs() < f32::EPSILON,
        "up"
    );
    assert!(
        (wheel_zoom(-SCROLL_ZOOM_PX) - 0.5).abs() < f32::EPSILON,
        "down"
    );
}
#[test]
fn a_tool_claims_primary_only_and_the_wheel_still_zooms() {
    let mut model = Model::default();
    let effects = update(
        &mut model,
        Intent::Axis(AxisGesture::PaneBody {
            slot: 7,
            reset: true,
            primary_free: false,
            drag: [20.0, 20.0],
            height: 100.0,
            auto: Some((1.0, 2.0)),
            total: 100,
            scroll: crate::constants::SCROLL_ZOOM_PX,
        }),
    );
    assert!(effects.is_empty());
    assert_eq!(model.viewport.px_per_bar(), 16.0);
    assert!(model.viewport.follows_live());
}
#[test]
fn inverted_axis_drag_mirrors_but_wheel_does_not_flip() {
    let mut model = Model::default();
    let auto = (10.0, 20.0);
    assert_eq!(
        update(
            &mut model,
            Intent::Axis(AxisGesture::Scale {
                target: ScaleTarget::Price { tape: true },
                reset: true,
                drag: 150.0,
                scroll: 200.0,
                auto: Some(auto),
                flip_span: Some(10.0),
                inverted: true,
            })
        ),
        [
            Effect::Scale {
                target: ScaleTarget::Price { tape: true },
                action: ScaleAction::Reset
            },
            Effect::Scale {
                target: ScaleTarget::Price { tape: true },
                action: ScaleAction::Zoom {
                    factor: (-1.0_f64).exp(),
                    auto,
                    flip_span: Some(10.0)
                }
            },
            Effect::Scale {
                target: ScaleTarget::Price { tape: true },
                action: ScaleAction::Zoom {
                    factor: (-1.0_f64).exp(),
                    auto,
                    flip_span: None
                }
            }
        ]
    );
    assert_eq!(
        update(
            &mut model,
            Intent::Axis(AxisGesture::Scale {
                target: ScaleTarget::Indicator(7),
                reset: true,
                drag: 150.0,
                scroll: 200.0,
                auto: None,
                flip_span: None,
                inverted: false,
            })
        ),
        [Effect::Scale {
            target: ScaleTarget::Indicator(7),
            action: ScaleAction::Reset
        }]
    );
}
#[test]
fn a_time_strip_shows_one_cursor_resize_on_hover_crosshair_while_held() {
    let cursor = |over, held, chart_reads| time_strip_cursor(over, held, chart_reads);
    assert_eq!(cursor(false, false, false), None);
    assert_eq!(cursor(false, false, true), None, "the chart's own pointer");
    assert_eq!(cursor(true, false, false), Some(StripCursor::Resize));
    assert_eq!(cursor(true, true, false), Some(StripCursor::Crosshair));
    assert_eq!(
        cursor(false, true, false),
        Some(StripCursor::Crosshair),
        "a held drag that left the strip keeps one crosshair"
    );
    assert_eq!(
        cursor(false, true, true),
        None,
        "over the candles the chart's crosshair reads; a second one never joins it"
    );
}
#[test]
fn indicator_divider_auto_reset_wins_over_drag() {
    let mut model = Model::default();
    assert_eq!(
        update(
            &mut model,
            Intent::Indicator(IndicatorGesture::Divider {
                slot: 4,
                reset: true,
                delta: 15.0,
                height: 80.0,
            })
        ),
        [Effect::IndicatorSizing {
            slot: 4,
            sizing: Sizing::Auto
        }]
    );
    assert_eq!(
        update(
            &mut model,
            Intent::Indicator(IndicatorGesture::Divider {
                slot: 4,
                reset: false,
                delta: -15.0,
                height: 80.0,
            })
        ),
        [Effect::IndicatorSizing {
            slot: 4,
            sizing: Sizing::Manual(95.0)
        }]
    );
}
