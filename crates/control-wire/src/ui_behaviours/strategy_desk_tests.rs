use super::*;

#[test]
fn script_order_controls_map_to_named_calls() {
    assert!(!ROWS.is_empty(), "the action chip declares its controls");
    for control in ROWS {
        assert!(control.id.starts_with("strategy.script."), "{}", control.id);
        let Mapping::Capabilities(calls) = control.mapping else {
            panic!("{} is excluded or pending", control.id);
        };
        assert_eq!(calls, ["strategy.script.action.set"], "{}", control.id);
    }
}
