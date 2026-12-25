//! The History press and its cancel through a fake window: the refusals that
//! name the field, and the run each answer reports.

use quantick_control::envelope::ActorKind;
use quantick_control_wire::command::Invoke;
use quantick_control_wire::history as wire;
use serde_json::{Value, json};

use super::*;
use crate::test_support::{FakeAccess, FakeTab, FakeWindow, loading, run_call};

fn window() -> FakeWindow {
    FakeWindow::new(vec![FakeTab::new(3, "WIN")])
}

fn call<C: Call<FakeWindow>>(window: &mut FakeWindow, input: Value) -> Result<Value, ControlError> {
    let mut access = FakeAccess::with_budget(0);
    run_call::<C, _>(window, &mut access, &FakeWindow::assistant(), &input)
}

#[test]
fn a_press_starts_the_run_and_moves_the_main_click_default() {
    let mut window = window();
    let result = call::<Load>(&mut window, json!({ "reach": "sessions:2" })).expect("pressed");
    assert_eq!(result["tab_id"], "3");
    assert_eq!(result["reach"], "sessions:2");
    assert_eq!(result["press"], "started");
    assert_eq!(result["status"]["state"], "loading");
    assert_eq!(result["status"]["reach"], "sessions:2");
    assert_eq!(result["status"]["main_reach"], "sessions:2");
    assert_eq!(window.default_reach, HistoryReach::Sessions(2));
}

#[test]
fn a_start_whose_run_ended_within_the_press_says_finished() {
    let mut window = window();
    window.tabs[0].start_finishes = true;
    let result = call::<Load>(&mut window, json!({ "reach": "hours:2" })).expect("pressed");
    assert_eq!(result["press"], "finished");
    assert_eq!(result["status"]["state"], "idle");
    assert_eq!(result["status"]["main_reach"], "hours:2");
}

#[test]
fn a_press_while_the_chart_fills_is_queued() {
    let mut window = window();
    window.tabs[0].filling = true;
    let result = call::<Load>(&mut window, json!({ "reach": "hours:3" })).expect("pressed");
    assert_eq!(result["press"], "queued");
    assert_eq!(result["status"]["state"], "queued");
    assert_eq!(result["status"]["main_reach"], "hours:3");
    assert_eq!(window.default_reach, HistoryReach::Hours(3));
}

#[test]
fn a_press_on_a_running_tab_says_so_and_moves_nothing() {
    let mut window = window();
    window.tabs[0].history = loading(HistoryReach::Hours(4));
    let result = call::<Load>(&mut window, json!({ "reach": "hours:1" })).expect("pressed");
    assert_eq!(result["press"], "already_running");
    assert_eq!(result["status"]["reach"], "hours:4");
    window.tabs[0].main_reach = HistoryReach::Hours(6);
    let again = call::<Load>(&mut window, json!({ "reach": "hours:1" })).expect("pressed");
    assert_eq!(again["status"]["main_reach"], "hours:6");
    assert_eq!(
        window.default_reach,
        crate::test_support::FAKE_DEFAULT_REACH
    );
}

#[test]
fn an_unparsable_reach_names_the_field_and_what_is_accepted() {
    let mut window = window();
    let error = call::<Load>(&mut window, json!({ "reach": "days:3" })).expect_err("refused");
    let details = error.context.details.expect("the refusal carries details");
    assert_eq!(details["field"], "reach");
    assert_eq!(details["sent"], "days:3");
    assert_eq!(
        details["accepted"],
        json!([
            format!("hours:1..={MAX_REACH_HOURS}"),
            format!("sessions:1..={MAX_REACH_SESSIONS}")
        ])
    );
    assert_eq!(
        error.context.next_steps,
        ["send reach as hours:N or sessions:N"]
    );
}

#[test]
fn a_feed_that_cannot_page_is_refused_before_anything_is_pressed() {
    let mut window = window();
    window.tabs[0].history_paging = false;
    let error = call::<Load>(&mut window, json!({ "reach": "hours:2" })).expect_err("refused");
    assert_eq!(error.message, "this tab's feed cannot page older trades");
    assert!(matches!(window.tabs[0].history, RunStatus::Idle));
}

#[test]
fn a_cancel_reports_what_it_cancelled_and_the_idle_run() {
    let mut window = window();
    window.tabs[0].history = RunStatus::Queued(HistoryReach::Hours(4));
    let result = call::<Cancel>(&mut window, json!({})).expect("cancelled");
    assert_eq!(result["cancelled"], "queued");
    assert_eq!(result["status"]["state"], RunStatus::Idle.token());
    let again = call::<Cancel>(&mut window, json!({})).expect("cancelled");
    assert_eq!(again["cancelled"], "nothing");
}

#[test]
fn an_idle_snapshot_carries_only_the_main_reach() {
    let snapshot = snapshot(RunStatus::Idle, HistoryReach::Hours(1));
    assert_eq!(snapshot.reach, None);
    assert_eq!(snapshot.main_reach, HistoryReach::Hours(1).token());
    assert_eq!(snapshot.back_to_unix_ms, None);
    assert_eq!(snapshot.prints_pulled, None);
}

/// What one act leaves behind: its answer, the run, the main click's target,
/// the window's default and the journal rows without their actor.
fn act(
    window: &mut FakeWindow,
    call: Invoke,
    by_hand: bool,
) -> (Result<Value, String>, String, HistoryReach, Vec<String>) {
    let mut registry = ActionRegistry::new();
    register(&mut registry).expect("both calls dock");
    let action = registry
        .lookup(call.id, call.version)
        .expect("the id names a docked call");
    action
        .input
        .validate(&call.input)
        .expect("the hand sends what the call decodes");
    let actor = if by_hand {
        FakeWindow::trader()
    } else {
        FakeWindow::assistant()
    };
    let mut access = FakeAccess::with_budget(0);
    let answer = (action.handler)(window, &mut access, &actor, &call.input);
    let rows = access
        .events
        .iter()
        .map(|event| format!("{:?} {:?}", event.kind, event.payload));
    (
        answer.map_err(|error| error.message),
        format!("{:?}", window.tabs[0].history),
        window.default_reach,
        rows.collect(),
    )
}

/// Each id runs the call it names, on the active tab, and the hand and an
/// agent get the same answer, the same tab and the same journal rows.
#[test]
fn each_command_runs_its_call_alike_for_the_hand_and_an_agent() {
    let queued = RunStatus::Queued(HistoryReach::Hours(4));
    let paging = loading(HistoryReach::Hours(4));
    type Row = (fn() -> Invoke, RunStatus, &'static str, &'static str);
    let load: fn() -> Invoke = || wire::load(HistoryReach::Hours(2).token());
    let rows: [Row; 5] = [
        (load, RunStatus::Idle, "press", "started"),
        (load, paging, "press", "already_running"),
        (wire::cancel, queued, "cancelled", "queued"),
        (wire::cancel, RunStatus::Idle, "cancelled", "nothing"),
        (load, queued, "press", "started"),
    ];
    assert_eq!(load().id, wire::LOAD_CAPABILITY_ID);
    assert_eq!(wire::cancel().id, wire::CANCEL_CAPABILITY_ID);
    for (command, before, field, verdict) in rows {
        let [hand, agent] = [true, false].map(|by_hand| {
            let mut window = window();
            window.tabs[0].history = before;
            act(&mut window, command(), by_hand)
        });
        assert_eq!(hand, agent, "{field} {verdict}");
        assert_eq!(hand.0.expect("answered")[field], verdict);
        assert!(hand.3.is_empty(), "a history act journals no row");
    }
}

/// Every target the button can hold survives its token, so a press loads the
/// reach it shows.
#[test]
fn every_target_the_button_offers_survives_the_call() {
    let ends = [
        HistoryReach::Hours(MAX_REACH_HOURS),
        HistoryReach::Sessions(MAX_REACH_SESSIONS),
    ];
    for reach in HistoryReach::PRESETS.into_iter().chain(ends) {
        let mut window = window();
        act(&mut window, wire::load(reach.token()), true)
            .0
            .expect("pressed");
        assert_eq!(window.default_reach, reach);
    }
}

/// A feed that cannot page refuses an agent. The hand's press reaches the
/// tab, which says how the run ended; a replayed hand press does too.
#[test]
fn only_an_agent_is_refused_on_a_feed_that_cannot_page() {
    let mut recorded_hand = FakeAccess::with_budget(0);
    recorded_hand.replayed = Some((ActorKind::HumanUi, "quantick-ui".to_owned()));
    let live = || FakeAccess::with_budget(0);
    let rows = [
        (FakeWindow::trader(), live(), true),
        (FakeWindow::assistant(), recorded_hand, true),
        (FakeWindow::assistant(), live(), false),
    ];
    for (actor, mut access, reaches_the_tab) in rows {
        let mut window = window();
        window.tabs[0].history_paging = false;
        window.tabs[0].start_finishes = true;
        let input = json!({ "reach": "hours:2" });
        let answer = run_call::<Load, _>(&mut window, &mut access, &actor, &input);
        assert_eq!(answer.is_ok(), reaches_the_tab);
        assert_eq!(window.tabs[0].last_history.is_some(), reaches_the_tab);
    }
}

/// The span is asked of the tab named, or the active one; a tab with nothing
/// older answers why and is no error.
#[test]
fn older_candles_are_asked_of_the_named_tab_and_the_answer_names_the_state() {
    use quantick_sources::candles::OlderCandles;
    let mut window = FakeWindow::new(vec![FakeTab::new(3, "WIN"), FakeTab::new(5, "WDO")]);
    let sent = call::<OlderCandlesInput>(&mut window, json!({})).expect("asked");
    assert_eq!(
        sent,
        json!({ "tab_id": "3", "sent": true, "state": "fetching" })
    );
    window.tabs[1].older_candles = (false, OlderCandles::RecordStartsHere);
    let ended = call::<OlderCandlesInput>(&mut window, json!({ "tab_id": "5" })).expect("asked");
    assert_eq!(
        ended,
        json!({ "tab_id": "5", "sent": false, "state": "record_starts_here" })
    );
    assert_eq!(window.tabs[0].older_candle_asks, [3]);
    assert_eq!(window.tabs[1].older_candle_asks, [5]);
    let gone = call::<OlderCandlesInput>(&mut window, json!({ "tab_id": "9" }));
    assert!(gone.is_err(), "no such tab");
}

/// The toolbar's row asks by hand: only an agent's request joins a replay's trace.
#[test]
fn older_candles_by_hand_stay_off_a_replays_trace() {
    use quantick_control_host::actions::ReplayTrace;
    let spec = <OlderCandlesInput as Call<FakeWindow>>::SPEC;
    assert_eq!(spec.replay, ReplayTrace::AgentsOnly);
}
