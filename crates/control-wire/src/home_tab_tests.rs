use super::*;

#[test]
fn additional_input_fields_are_rejected() {
    assert!(serde_json::from_value::<HomeShowInput>(serde_json::json!({})).is_ok());
    let extra = serde_json::json!({"tab_id": "1"});
    assert!(serde_json::from_value::<HomeShowInput>(extra.clone()).is_err());
    assert!(serde_json::from_value::<HomeLeaveInput>(serde_json::json!({})).is_ok());
    assert!(serde_json::from_value::<HomeLeaveInput>(extra).is_err());
}
