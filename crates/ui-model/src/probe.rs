//! A counter for tests that need a surface with no product behaviour. The
//! test-only catalog in `ui-egui/src/surfaces/tests/probe_catalog.rs` docks it.
pub struct Model;
impl crate::Model for Model {
    type State = i64;
    type Intent = i64;
    type Effects = i64;
    fn update(state: &mut i64, delta: i64) -> i64 {
        *state += delta;
        *state
    }
}
