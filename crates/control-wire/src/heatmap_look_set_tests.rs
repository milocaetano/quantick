use super::*;

#[test]
fn the_wire_takes_either_value_and_nothing_else() {
    for text in [
        r#"{"tab_id":"1","pane_id":"0"}"#,
        r#"{"tab_id":"1","pane_id":"0","opacity":"0.5"}"#,
        r#"{"tab_id":"1","pane_id":"0","gamma":"1.2","opacity":"1"}"#,
    ] {
        assert!(
            serde_json::from_str::<HeatmapLookSetInput>(text).is_ok(),
            "{text}"
        );
    }
    for bad in [
        r#"{"tab_id":"1","pane_id":"0","gamma":1.2}"#,
        r#"{"tab_id":"1","pane_id":"0","gamma":"01.2"}"#,
        r#"{"tab_id":"1","pane_id":"0","contrast":"1"}"#,
        r#"{"pane_id":"0","gamma":"1"}"#,
    ] {
        assert!(
            serde_json::from_str::<HeatmapLookSetInput>(bad).is_err(),
            "{bad}"
        );
    }
}
