use super::*;

#[test]
fn the_input_names_its_pane_and_refuses_anything_else() {
    let input: TapeMarketFoldInput =
        serde_json::from_str(r#"{"tab_id":"1","pane_id":"0","enabled":false}"#).unwrap();
    assert!(!input.clone().result(true).enabled);
    for bad in [
        r#"{"tab_id":"1","pane_id":"0"}"#,
        r#"{"tab_id":"1","pane_id":"0","enabled":"no"}"#,
        r#"{"tab_id":"1","pane_id":"0","enabled":true,"view":"tape"}"#,
    ] {
        assert!(
            serde_json::from_str::<TapeMarketFoldInput>(bad).is_err(),
            "{bad}"
        );
    }
}
