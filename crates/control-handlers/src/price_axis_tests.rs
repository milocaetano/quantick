//! The price and tape calls through the fake window: what the pane is asked
//! to do, and what each call refuses before anything moves.
use super::*;
use crate::test_support::{FakePane, FakeTab, FakeTape, FakeWindow};
use quantick_control::envelope::ActorContext;
use quantick_control::error::codes;
use quantick_control_wire::tape_view::TapeViewSnapshot;
use quantick_orderflow::LaneWindow;
use quantick_orderflow::tape_view::TapeEnd;
use serde_json::{Value, json};

/// One tab (id 1) whose pane (id 2) has no native tape.
fn window() -> FakeWindow {
    let mut tab = FakeTab::new(1, "BTCUSDT");
    tab.panes.push(FakePane::with_trades(2, 50, []));
    FakeWindow::new(vec![tab])
}

fn pane(window: &FakeWindow) -> &FakePane {
    &window.tabs[0].panes[0]
}

fn set_price<H: AddressedPanePort<Pane: AxisPane> + ?Sized>(
    host: &mut H,
    _: &mut (),
    actor: &ActorContext,
    input: &Value,
) -> Result<Value, ControlError> {
    let mut access = crate::test_support::FakeAccess::default();
    crate::call::handler::<PriceAxis, H, crate::test_support::FakeAccess>()(
        host,
        &mut access,
        actor,
        input,
    )
}

fn set_tape<H: AddressedPanePort<Pane: AxisPane> + ?Sized>(
    host: &mut H,
    _: &mut (),
    actor: &ActorContext,
    input: &Value,
) -> Result<Value, ControlError> {
    let mut access = crate::test_support::FakeAccess::default();
    crate::call::handler::<TapeView, H, crate::test_support::FakeAccess>()(
        host,
        &mut access,
        actor,
        input,
    )
}

#[test]
fn a_price_call_frames_or_fits_the_addressed_pane_and_answers_its_framing() {
    let (mut window, actor) = (window(), FakeWindow::assistant());
    window.tabs[0].panes.push(FakePane::with_trades(3, 50, []));
    let manual = json!({"tab_id": "1", "pane_id": "2",
        "mode": {"kind": "manual", "low": "10", "high": "20"}});
    let answer = set_price(&mut window, &mut (), &actor, &manual).unwrap();
    assert_eq!(answer["pane_id"], "2");
    assert!(answer["viewport"].is_object(), "{answer}");
    let auto = json!({"tab_id": "1", "pane_id": "2", "mode": {"kind": "auto"}});
    set_price(&mut window, &mut (), &actor, &auto).unwrap();
    assert_eq!(pane(&window).framed, vec![Some((10.0, 20.0)), None]);
    assert!(
        window.tabs[0].panes[1].framed.is_empty(),
        "the tab's other pane keeps its framing"
    );
}

#[test]
fn a_price_call_refuses_bad_bounds_and_unknown_panes_before_framing() {
    let (mut window, actor) = (window(), FakeWindow::assistant());
    let inverted = json!({"tab_id": "1", "pane_id": "2",
        "mode": {"kind": "manual", "low": "20", "high": "10"}});
    let error = set_price(&mut window, &mut (), &actor, &inverted).unwrap_err();
    assert!(format!("{error:?}").contains("low below high"), "{error:?}");
    for (tab, pane) in [("1", "9"), ("9", "2")] {
        let elsewhere = json!({"tab_id": tab, "pane_id": pane, "mode": {"kind": "auto"}});
        let error = set_price(&mut window, &mut (), &actor, &elsewhere).unwrap_err();
        assert_eq!(error.code.as_str(), codes::INVALID_REQUEST, "{tab}/{pane}");
    }
    for mode in [
        json!({"kind": "manual", "low": "100", "high": "100"}),
        json!({"kind": "manual", "low": "NaN", "high": "110"}),
        json!({"kind": "manual", "low": "90"}),
        json!({"kind": "unknown"}),
    ] {
        let input = json!({"tab_id": "1", "pane_id": "2", "mode": mode});
        let error = set_price(&mut window, &mut (), &actor, &input).unwrap_err();
        assert_eq!(error.code.as_str(), codes::INVALID_REQUEST, "{mode}");
    }
    assert!(pane(&window).framed.is_empty());
}

#[test]
fn a_tape_call_moves_the_window_before_the_end_and_needs_a_native_tape() {
    let (mut window, actor) = (window(), FakeWindow::assistant());
    let input = json!({"tab_id": "1", "pane_id": "2",
        "end": {"kind": "past", "end_unix_ms": 5_000},
        "window": {"kind": "fixed", "ms": 60_000}, "file": true});
    let error = set_tape(&mut window, &mut (), &actor, &input).unwrap_err();
    assert!(format!("{error:?}").contains(NO_NATIVE_TAPE), "{error:?}");
    let frame = TapeViewSnapshot::new(
        TapeEnd::Past { end_ms: 5_000 },
        LaneWindow::Fixed { ms: 60_000 },
        60_000,
        None,
    );
    window.tabs[0].panes[0].tape = Some(FakeTape {
        frame: Some(frame.clone()),
        ..FakeTape::default()
    });
    let answer = set_tape(&mut window, &mut (), &actor, &input).unwrap();
    assert_eq!(answer["tape"], serde_json::to_value(&frame).unwrap());
    let tape = pane(&window).tape.as_ref().unwrap();
    assert_eq!(tape.window, Some((LaneWindow::Fixed { ms: 60_000 }, true)));
    assert_eq!(tape.end, Some(TapeEnd::Past { end_ms: 5_000 }));
}

/// Two tabs, 1 with panes 2 and 3 and 4 with pane 5, every axis open.
fn three_panes() -> FakeWindow {
    let tab = |id, panes: &[u64]| {
        let mut tab = FakeTab::new(id, "BTCUSDT");
        let panes = panes.iter();
        tab.panes = panes.map(|&id| FakePane::with_trades(id, 50, [])).collect();
        tab
    };
    FakeWindow::new(vec![tab(1, &[2, 3]), tab(4, &[5])])
}

fn open_axes(window: &FakeWindow) -> Vec<bool> {
    let panes = window.tabs.iter().flat_map(|tab| &tab.panes);
    panes.map(|pane| pane.axis_open).collect()
}

fn ask<C: Call<FakeWindow>>(window: &mut FakeWindow, input: &Value) -> Result<Value, ControlError> {
    let mut access = crate::test_support::FakeAccess::default();
    let handler = crate::call::handler::<C, FakeWindow, crate::test_support::FakeAccess>();
    handler(window, &mut access, &FakeWindow::assistant(), input)
}

/// The call chooses the axis menu's own row: closing twice is one change, every
/// other pane keeps its axis, and a bad address or input moves nothing.
#[test]
fn the_open_call_moves_the_addressed_axis_alone_and_answers_what_stands() {
    let mut window = three_panes();
    let close = json!({"tab_id": "1", "pane_id": "3", "open": false});
    for changed in [true, false] {
        assert_eq!(
            ask::<PriceAxisOpen>(&mut window, &close).unwrap(),
            json!({"tab_id": "1", "pane_id": "3", "open": false, "changed": changed})
        );
        assert_eq!(open_axes(&window), [true, false, true]);
    }
    let row = MenuIntent::SetPaneSwitch {
        id: pane_setting::PRICE_AXIS.id.into(),
        on: false,
    };
    assert_eq!(window.menu_choices[0], (3, row));
    for input in [
        json!({"tab_id": "9", "pane_id": "3", "open": true}),
        json!({"tab_id": "1", "pane_id": "5", "open": true}),
        json!({"tab_id": "1", "pane_id": "3", "open": true, "extra": 1}),
        json!({"tab_id": "1", "pane_id": "3"}),
        json!({"tab_id": "1", "pane_id": "3", "open": "yes"}),
    ] {
        let error = ask::<PriceAxisOpen>(&mut window, &input).unwrap_err();
        assert_eq!(error.code.as_str(), codes::INVALID_REQUEST, "{input}");
    }
    assert_eq!(open_axes(&window), [true, false, true], "moved nothing");
}

/// Every pane of every tab ends in the state asked, only those that stood
/// otherwise count as changed, and a pane address is refused.
#[test]
fn the_open_all_call_moves_every_axis_that_stands_otherwise() {
    let mut window = three_panes();
    window.tabs[0].panes[1].axis_open = false;
    for (open, changed) in [(false, "2"), (false, "0"), (true, "3")] {
        assert_eq!(
            ask::<PriceAxisOpenAll>(&mut window, &json!({"open": open})).unwrap(),
            json!({"open": open, "panes": "3", "changed": changed})
        );
        assert_eq!(open_axes(&window), [open; 3]);
    }
    for input in [json!({}), json!({"open": true, "pane_id": "2"})] {
        let error = ask::<PriceAxisOpenAll>(&mut window, &input).unwrap_err();
        assert_eq!(error.code.as_str(), codes::INVALID_REQUEST, "{input}");
    }
}
