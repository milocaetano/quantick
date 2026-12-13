use super::*;

#[test]
fn the_wire_fold_is_the_lane_fold_and_refuses_anything_else() {
    for fold in [TapeFold::Open, TapeFold::Candles, TapeFold::Tape] {
        assert_eq!(TapeFold::from(LaneFold::from(fold)), fold);
    }
    let input: TapeFoldInput =
        serde_json::from_str(r#"{"tab_id":"1","pane_id":"0","fold":"candles"}"#).unwrap();
    assert_eq!(input.fold, TapeFold::Candles);
    for bad in [
        r#"{"tab_id":"1","pane_id":"0","fold":"left"}"#,
        r#"{"tab_id":"1","pane_id":"0"}"#,
        r#"{"tab_id":"1","pane_id":"0","fold":"open","width":1}"#,
    ] {
        assert!(serde_json::from_str::<TapeFoldInput>(bad).is_err(), "{bad}");
    }
}
