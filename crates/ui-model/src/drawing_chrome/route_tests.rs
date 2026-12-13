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
