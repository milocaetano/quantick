use super::*;

#[test]
fn negotiation_returns_the_requested_version_when_supported() {
    assert_eq!(negotiate("2025-03-26"), "2025-03-26");
    assert_eq!(negotiate("2024-11-05"), "2024-11-05");
    assert_eq!(negotiate("2099-01-01"), LATEST_PROTOCOL_VERSION);
    assert_eq!(negotiate(""), LATEST_PROTOCOL_VERSION);
}

#[test]
fn annotations_serialize_in_the_wire_casing() {
    let value = serde_json::to_value(ToolAnnotations::observer_read("x")).unwrap();
    assert_eq!(value["readOnlyHint"], true);
    assert_eq!(value["destructiveHint"], false);
    assert_eq!(value["idempotentHint"], true);
    assert_eq!(value["openWorldHint"], false);
}

#[test]
fn a_control_error_becomes_a_tool_execution_error_with_its_code() {
    let error = ControlError::invalid_request("nope");
    let result = ToolResult::control_error(&error);
    assert!(result.is_error);
    assert_eq!(
        result.structured_content.as_ref().unwrap()["error"]["code"],
        "control.invalid_request"
    );
    let Content::Text { text } = &result.content[0] else {
        panic!("an error returns text");
    };
    assert!(text.starts_with("control.invalid_request: nope"));
}
