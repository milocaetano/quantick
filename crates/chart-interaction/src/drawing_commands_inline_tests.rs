use super::*;
#[test]
fn paper_consumption_prevents_every_drawing_cancellation() {
    let mut visited = Vec::new();
    consume_escape(|layer| {
        visited.push(layer);
        layer == EscapeLayer::Paper
    });
    assert_eq!(visited, [EscapeLayer::Rail, EscapeLayer::Paper]);
}
#[test]
fn absent_gestures_reach_pointer_after_the_inline_editor() {
    let mut visited = Vec::new();
    consume_escape(|layer| {
        visited.push(layer);
        false
    });
    assert_eq!(
        visited,
        [
            EscapeLayer::Rail,
            EscapeLayer::Paper,
            EscapeLayer::Confirmation,
            EscapeLayer::QuickRange,
            EscapeLayer::InlineText,
            EscapeLayer::Draft,
            EscapeLayer::Selection,
            EscapeLayer::Pointer,
            EscapeLayer::HistoryRun
        ]
    );
}
#[test]
fn an_armed_tool_takes_escape_before_a_history_run() {
    let mut visited = Vec::new();
    consume_escape(|layer| {
        visited.push(layer);
        layer == EscapeLayer::Pointer
    });
    assert!(!visited.contains(&EscapeLayer::HistoryRun));
}
