use super::*;

#[test]
fn the_wire_view_is_the_lane_view() {
    for (view, lane) in [
        (TapeView::Beside, LaneView::Beside),
        (TapeView::Candles, LaneView::CandlesOnly),
        (TapeView::Tape, LaneView::TapeOnly),
    ] {
        assert_eq!(LaneView::from(view), lane);
        assert_eq!(TapeView::from(lane), view);
    }
}

#[test]
fn the_wire_words_are_the_documented_ones_and_nothing_else() {
    for (word, view) in [
        ("beside", TapeView::Beside),
        ("candles", TapeView::Candles),
        ("tape", TapeView::Tape),
    ] {
        let text = format!(r#"{{"tab_id":"1","pane_id":"0","view":"{word}"}}"#);
        let input: TapeViewSetInput = serde_json::from_str(&text).unwrap();
        assert_eq!(input.view, view);
    }
    for bad in [
        r#"{"tab_id":"1","pane_id":"0","view":"open"}"#,
        r#"{"tab_id":"1","pane_id":"0"}"#,
        r#"{"tab_id":"1","pane_id":"0","view":"tape","width":1}"#,
    ] {
        assert!(
            serde_json::from_str::<TapeViewSetInput>(bad).is_err(),
            "{bad}"
        );
    }
}
