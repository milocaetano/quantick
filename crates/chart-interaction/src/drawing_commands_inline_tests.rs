use super::*;
#[test]
fn paper_consumption_prevents_every_drawing_cancellation() {
    let mut visited = Vec::new();
    _ = consume_escape(|layer| {
        visited.push(layer);
        layer == EscapeLayer::Paper
    });
    assert_eq!(visited, [EscapeLayer::Rail, EscapeLayer::Paper]);
}
#[test]
fn absent_gestures_reach_pointer_after_the_inline_editor() {
    let mut visited = Vec::new();
    _ = consume_escape(|layer| {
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
    _ = consume_escape(|layer| {
        visited.push(layer);
        layer == EscapeLayer::Pointer
    });
    assert!(!visited.contains(&EscapeLayer::HistoryRun));
}
/// Esc peels one layer a press, from the one nearest the hand: a half-drawn
/// object first, else a pending delete confirmation, else the selection,
/// else the armed tool.
#[test]
fn escape_peels_one_layer_at_a_time() {
    use EscapeLayer::*;
    for (held, peeled) in [
        (
            vec![Selection, Draft, Pointer],
            vec![Draft, Selection, Pointer],
        ),
        (
            vec![Pointer, Selection, Confirmation],
            vec![Confirmation, Selection, Pointer],
        ),
    ] {
        let mut held = held;
        let mut peeled_now = Vec::new();
        for _ in 0..held.len() {
            _ = consume_escape(|layer| {
                let at = held.iter().position(|held| *held == layer);
                if let Some(at) = at {
                    held.remove(at);
                    peeled_now.push(layer);
                }
                at.is_some()
            });
        }
        assert_eq!(peeled_now, peeled);
        assert!(held.is_empty(), "nothing is left to take the next Esc");
    }
}
