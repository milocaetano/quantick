use super::*;

#[test]
fn only_the_id_is_accepted() {
    let ok = serde_json::json!({"id": "depth"});
    assert!(serde_json::from_value::<WidgetInput>(ok).is_ok());
    let extra = serde_json::json!({"id": "depth", "tab_id": "1"});
    assert!(serde_json::from_value::<WidgetInput>(extra).is_err());
}
