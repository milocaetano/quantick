//! The router through the headless desk: what a manager row asks lands in the marks.
use crate::testkit::Desk;
use quantick_chart_interaction::pane::ObjectAction;
use std::time::Instant;

#[test]
fn the_object_manager_toggles_eye_lock_and_z_order_per_row() {
    let mut desk = Desk::new(Instant::now()).with_marks("horizontal-line", &[250.0, 350.0]);
    let [first, second] = [0, 1].map(|index| desk.marks().items()[index].id);
    let hidden_price = desk.marks().items()[0].points[0].price;

    desk.object(ObjectAction::ToggleHidden(first));
    assert!(desk.marks().items()[0].hidden, "the row's eye hides it");

    desk.object(ObjectAction::ToggleLocked(second));
    assert!(desk.marks().items()[1].locked, "the row's lock locks it");

    desk.object(ObjectAction::BringToFront(first));
    assert_eq!(
        desk.marks().items()[1].points[0].price,
        hidden_price,
        "Front moves the object to the top of the z-order"
    );
}

#[test]
fn a_ninth_notice_in_one_frame_is_kept_in_order() {
    let now = Instant::now();
    let mut effects = super::route::DrawingEffects::default();
    for index in 0..9 {
        effects.note(format!("notice {index}"), now);
    }
    assert_eq!(effects.notices.len(), 9);
    assert_eq!(
        effects.notices.last().map(|n| n.0.as_str()),
        Some("notice 8")
    );
}

/// A held profile range on the desk's flow pane: bar 1.5 to 2.5, priced at `high`.
fn desk_with_range(desk: Desk, high: f64) -> Desk {
    use super::quick_range::{Intent, Owner};
    use quantick_chart_interaction::pane::PaneSide;
    use quantick_chart_interaction::quick_range::{GestureArea, GestureEligibility};
    use quantick_drawings::{ChartPoint, DrawingBand};
    let mut desk = desk;
    let owner = Owner {
        tab: 1,
        side: PaneSide::Flow,
        pane: 2,
        revision: 0,
        layout: None,
    };
    let state = desk.quick_range();
    for intent in [
        Intent::Press {
            owner,
            position: [1.0, 1.0],
            value: ChartPoint::at_time(1.5, high, Some(1)),
            eligibility: GestureEligibility {
                pointer_tool: true,
                unoccluded: true,
                area: GestureArea {
                    min: [0.0; 2],
                    max: [100.0; 2],
                },
            },
            band: DrawingBand::Price,
        },
        Intent::Drag {
            owner,
            position: [30.0, 30.0],
            value: ChartPoint::at_time(2.5, 101.0, Some(2)),
            threshold_px: 4.0,
            level: false,
        },
        Intent::Release(owner),
    ] {
        drop(super::quick_range::update(state, intent));
    }
    desk
}

fn convert_profile(desk: &mut Desk) {
    use super::quick_range::{Action, Intent};
    desk.chrome(super::Intent::QuickRange(Intent::Convert(Action::Profile)));
}

fn range_is_ready(desk: &mut Desk) -> bool {
    use super::quick_range::{Action, Intent, update};
    update(desk.quick_range(), Intent::Convert(Action::Profile))
        .place_quick_range
        .is_some()
}

#[test]
fn a_range_that_cannot_be_serialized_keeps_the_range_and_says_nothing() {
    let mut desk = desk_with_range(Desk::new(Instant::now()), f64::MAX);
    convert_profile(&mut desk);
    assert!(desk.calls().is_empty(), "no capability ran");
    assert!(desk.marks().items().is_empty());
    assert!(desk.toasts().is_empty(), "no refusal toast");
    assert!(range_is_ready(&mut desk), "the same range is Ready again");
}

#[test]
fn a_refused_conversion_finishes_the_token_and_explains_the_retry() {
    use quantick_control::error::ControlError;
    let refusal = ControlError::invalid_request("the series changed");
    let mut desk = desk_with_range(Desk::new(Instant::now()).refusing(refusal), 100.0);
    convert_profile(&mut desk);
    assert_eq!(desk.calls().len(), 1, "the registered capability was asked");
    assert!(desk.marks().items().is_empty());
    assert_eq!(
        desk.toasts(),
        ["The drawing could not be placed; the temporary range is still available."]
    );
    assert!(range_is_ready(&mut desk), "the token finished; retry works");
}
