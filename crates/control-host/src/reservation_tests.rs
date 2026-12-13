use super::*;
#[test]
fn unpainted_targets_leave_admission_capacity_and_cannot_exceed_frame_budget() {
    assert_eq!(reserved_paint_slots(8, 0), 3);
    assert_eq!(reserved_paint_slots(8, 3), 1);
    assert_eq!(reserved_paint_slots(8, 4), 0);
    assert_eq!(reserved_paint_slots(1, 0), 1);
}
