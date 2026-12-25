use super::*;
use crate::test_support::{FakeAccess, FakePane, FakeTab, FakeWindow};
use quantick_chart_interaction::pane::LockMarkPick;
use quantick_control::error::codes;
use quantick_orderflow::LaneWindow;
use serde_json::json;

/// One tab, 4, with two panes, 10 and 11, of one market.
fn window() -> FakeWindow {
    let mut tab = FakeTab::new(4, "BTCUSDT");
    tab.panes = vec![
        FakePane::with_trades(10, 2, []),
        FakePane::with_trades(11, 2, []),
    ];
    FakeWindow::new(vec![tab])
}

type Handler = quantick_control_host::actions::ActionHandler<FakeWindow, FakeAccess>;

fn call(handler: Handler, window: &mut FakeWindow, input: Value) -> Result<Value, ControlError> {
    let mut access = FakeAccess::with_budget(0);
    handler(window, &mut access, &FakeWindow::assistant(), &input)
}

fn invoke() -> Handler {
    crate::call::handler::<PaneMenuChoice, _, _>()
}

fn invoke_v1() -> Handler {
    crate::call::handler::<PaneMenuV1, _, _>()
}

fn set_price_tag_progress() -> Handler {
    crate::call::handler::<PriceTagProgressInput, _, _>()
}

fn set_flip_on_drag() -> Handler {
    crate::call::handler::<PriceAxisFlipInput, _, _>()
}

/// Each wire choice reaches the owner as the row's own intent, and the
/// answer names it as applied (a typed duration in milliseconds).
#[test]
fn each_wire_choice_reaches_the_owner_as_the_rows_intent() {
    let rows = [
        (
            json!({"set_price_inverted": true}),
            MenuIntent::SetPriceInverted(true),
        ),
        (
            json!({"set_flip_on_drag": false}),
            MenuIntent::SetFlipOnDrag(false),
        ),
        (
            json!({"set_pane_switch": {"id": "flip_on_drag", "on": false}}),
            MenuIntent::SetPaneSwitch {
                id: "flip_on_drag".into(),
                on: false,
            },
        ),
        (
            json!({"set_bar_progress": false}),
            MenuIntent::SetBarProgress(false),
        ),
        (
            json!({"set_ignore_flow_opening": true}),
            MenuIntent::SetIgnoreFlowOpening(true),
        ),
        (
            json!({"set_lane_window": "90s"}),
            MenuIntent::SetLaneWindow(LaneWindow::Fixed { ms: 90_000 }),
        ),
        (
            json!({"set_lane_window": "auto"}),
            MenuIntent::SetLaneWindow(LaneWindow::default()),
        ),
        (
            json!({"lock_mark": {"break_even": false}}),
            MenuIntent::LockMark(LockMarkPick::BreakEven(false)),
        ),
    ];
    for (choice, intent) in rows {
        let mut window = window();
        let input = json!({"tab_id": "4", "pane_id": "11", "choice": choice});
        let answer = call(invoke(), &mut window, input.clone()).expect("applies");
        assert_eq!(
            answer["choice"],
            serde_json::to_value(&intent).unwrap(),
            "{choice}"
        );
        assert_eq!(
            (&answer["tab_id"], &answer["pane_id"]),
            (&input["tab_id"], &input["pane_id"])
        );
        assert_eq!(window.menu_choices, [(11, intent)], "{choice}");
    }
}

/// An unknown address, a choice that is no row's or that names a drawing,
/// a typo in a duration and stray fields are refused before anything changes.
#[test]
fn a_bad_address_or_choice_is_refused_before_anything_changes() {
    let mut window = window();
    for input in [
        json!({"tab_id": "9", "pane_id": "10", "choice": {"set_price_inverted": true}}),
        json!({"tab_id": "4", "pane_id": "99", "choice": {"set_price_inverted": true}}),
        json!({"tab_id": "4", "pane_id": "10", "choice": {"select_drawing": 1}}),
        json!({"tab_id": "4", "pane_id": "10", "choice": {"set_drawing_autosave": false}}),
        json!({"tab_id": "4", "pane_id": "10", "choice": "open_discipline"}),
        json!({"tab_id": "4", "pane_id": "10", "choice": {"set_lane_window": "fast"}}),
        json!({"tab_id": "4", "pane_id": "10", "choice": {"set_price_inverted": "yes"}}),
        json!({"tab_id": "4", "pane_id": "10", "choice": {"set_price_inverted": true}, "extra": 1}),
        json!({"tab_id": "4", "pane_id": "10"}),
    ] {
        assert!(
            call(invoke(), &mut window, input.clone()).is_err(),
            "{input}"
        );
    }
    assert!(window.menu_choices.is_empty());
}

/// The alias lands on the generic door: off then off again is one change,
/// the whole market reads it, and a bad address or input keeps nothing.
#[test]
fn the_price_tag_alias_switches_through_the_menu_door() {
    let mut window = window();
    let off = json!({"tab_id": "4", "pane_id": "11", "on": false});
    let first = call(set_price_tag_progress(), &mut window, off.clone()).unwrap();
    assert_eq!(
        first,
        json!({"tab_id": "4", "pane_id": "11", "on": false, "changed": true})
    );
    let again = call(set_price_tag_progress(), &mut window, off).unwrap();
    assert_eq!(again["changed"], false, "the same value is no change");
    assert_eq!(
        window.menu_choices,
        vec![(11, MenuIntent::SetBarProgress(false)); 2]
    );
    assert!(!window.price_tag_progress(4), "the tab's market follows");
    for input in [
        json!({"tab_id": "9", "pane_id": "0", "on": true}),
        json!({"tab_id": "4", "pane_id": "99", "on": true}),
        json!({"tab_id": "4", "pane_id": "10", "on": true, "extra": 1}),
        json!({"tab_id": "4", "pane_id": "10"}),
        json!({"tab_id": "4", "pane_id": "10", "on": "no"}),
    ] {
        assert!(
            call(set_price_tag_progress(), &mut window, input.clone()).is_err(),
            "{input}"
        );
    }
    assert_eq!(window.progress_off, [4], "kept nothing");
}

fn flips(window: &FakeWindow) -> Vec<bool> {
    let panes = window.tabs[0].panes.iter();
    panes.map(|pane| pane.flip_on_drag).collect()
}

/// The flip alias lands on the menu door: off then off again is one change,
/// the tab's other pane keeps its own, and a bad address or input is refused
/// and moves nothing.
#[test]
fn the_flip_call_switches_the_addressed_pane_alone_and_answers_what_stands() {
    let mut window = window();
    let off = json!({"tab_id": "4", "pane_id": "10", "on": false});
    let first = call(set_flip_on_drag(), &mut window, off.clone()).unwrap();
    assert_eq!(
        first,
        json!({"tab_id": "4", "pane_id": "10", "on": false, "changed": true})
    );
    let again = call(set_flip_on_drag(), &mut window, off).unwrap();
    assert_eq!(again["changed"], false, "the same value is no change");
    assert_eq!(flips(&window), [false, true]);
    for input in [
        json!({"tab_id": "9", "pane_id": "10", "on": true}),
        json!({"tab_id": "4", "pane_id": "99", "on": true}),
        json!({"tab_id": "4", "pane_id": "10", "on": true, "extra": 1}),
        json!({"tab_id": "4", "pane_id": "10"}),
        json!({"tab_id": "4", "pane_id": "10", "on": "no"}),
    ] {
        let error = call(set_flip_on_drag(), &mut window, input.clone()).unwrap_err();
        assert_eq!(error.code.as_str(), codes::INVALID_REQUEST, "{input}");
    }
    assert_eq!(flips(&window), [false, true], "moved nothing");
}

/// Version 1 keeps the choices `v0.1.0` published: a later choice is refused
/// there before anything changes, and version 2 applies it.
#[test]
fn a_choice_added_after_version_1_is_refused_there_and_applied_at_version_2() {
    let input = json!({"tab_id": "4", "pane_id": "11", "choice": {"set_trade_scope": "session"}});
    let mut window = window();
    let refused = call(invoke_v1(), &mut window, input.clone()).unwrap_err();
    assert_eq!(refused.code.as_str(), codes::INVALID_REQUEST, "{refused:?}");
    assert!(window.menu_choices.is_empty());
    call(invoke(), &mut window, input).expect("applies at version 2");
    assert_eq!(
        window.menu_choices,
        [(11, MenuIntent::SetTradeScope(TradeScope::Session))]
    );
    let v1 = v1_descriptor().input_schema.to_string();
    assert!(!v1.contains("set_trade_scope") && !v1.contains("TradeScope"));
    assert!(
        v2_descriptor()
            .input_schema
            .to_string()
            .contains("set_trade_scope")
    );
}
