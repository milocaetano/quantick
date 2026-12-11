//! The flip call through the fake window: what the addressed pane is asked,
//! and what the call refuses before anything moves.
use super::*;
use crate::test_support::{FakePane, FakeTab, FakeWindow};
use quantick_control::error::codes;
use serde_json::json;

/// One tab (id 1) with two panes (ids 2 and 3).
fn window() -> FakeWindow {
    let mut tab = FakeTab::new(1, "BTCUSDT");
    tab.panes.push(FakePane::with_trades(2, 50, []));
    tab.panes.push(FakePane::with_trades(3, 50, []));
    FakeWindow::new(vec![tab])
}

fn call(window: &mut FakeWindow, input: &Value) -> Result<Value, ControlError> {
    set(window, &mut (), &FakeWindow::assistant(), input)
}

fn flips(window: &FakeWindow) -> Vec<bool> {
    let panes = window.tabs[0].panes.iter();
    panes.map(|pane| pane.flip_on_drag).collect()
}

/// Off then off again is one change; the answer names the pane and the
/// value; the tab's other pane keeps its own.
#[test]
fn the_flip_call_switches_the_addressed_pane_alone_and_answers_what_stands() {
    let mut window = window();
    let off = json!({"tab_id": "1", "pane_id": "2", "on": false});
    assert_eq!(
        call(&mut window, &off).unwrap(),
        json!({"tab_id": "1", "pane_id": "2", "on": false, "changed": true})
    );
    assert_eq!(call(&mut window, &off).unwrap()["changed"], false);
    assert_eq!(flips(&window), [false, true]);
}

/// An unknown tab or pane, an unknown field and a missing or mistyped
/// value are refused before anything moves.
#[test]
fn a_bad_address_or_input_is_refused_and_moves_nothing() {
    let mut window = window();
    for input in [
        json!({"tab_id": "9", "pane_id": "2", "on": false}),
        json!({"tab_id": "1", "pane_id": "9", "on": false}),
        json!({"tab_id": "1", "pane_id": "2", "on": false, "extra": 1}),
        json!({"tab_id": "1", "pane_id": "2"}),
        json!({"tab_id": "1", "pane_id": "2", "on": "no"}),
    ] {
        let error = call(&mut window, &input).unwrap_err();
        assert_eq!(error.code.as_str(), codes::INVALID_REQUEST, "{input}");
    }
    assert_eq!(flips(&window), [true, true]);
}
