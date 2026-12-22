use super::*;

#[test]
fn the_revert_slot_lists_what_comes_back_and_offers_the_undo_only_when_clean() {
    let changes = ["timeframe".to_owned(), "EMA".to_owned()];
    let revert = RevertSlot::of("Scalp", &changes, true);
    let press = revert.press().unwrap();
    assert_eq!(press.action, ToolbarAction::RevertWorkspace);
    assert_eq!(press.capability, "workspace.revert");
    assert_eq!(
        press.hover,
        "Discard layout changes, back to \u{201c}Scalp\u{201d} as saved: timeframe, EMA"
    );
    let undo = RevertSlot::of("Scalp", &[], true);
    let press = undo.press().unwrap();
    assert_eq!(press.action, ToolbarAction::UndoRevertWorkspace);
    assert_eq!(
        (press.hover, press.capability),
        (UNDO_REVERT_HOVER, "workspace.revert.undo")
    );
    assert_eq!(RevertSlot::of("Scalp", &[], false), RevertSlot::Empty);
    assert_eq!(RevertSlot::Empty.press(), None);
}

#[test]
fn each_capsule_button_names_its_workspace_command_and_no_other_action_does() {
    let named = [
        (ToolbarAction::SaveWorkspace, WorkspaceCommand::SaveTo),
        (ToolbarAction::RevertWorkspace, WorkspaceCommand::Revert),
        (
            ToolbarAction::UndoRevertWorkspace,
            WorkspaceCommand::UndoRevert,
        ),
    ];
    for (action, command) in named {
        assert_eq!(action.workspace_command(), Some(command));
    }
    assert_eq!(ToolbarAction::ToggleDock.workspace_command(), None);
}

#[test]
fn each_trade_and_window_button_names_its_command_and_no_other_action_does() {
    use ToolbarAction as A;
    use serde_json::json;
    let call = |id: &'static str, input| Some((id, input));
    let market = |side| {
        call(
            "trade.order.place",
            json!({ "side": side, "kind": "market" }),
        )
    };
    let rows = [
        (A::PaperBuy, market("buy"), None),
        (A::PaperSell, market("sell"), None),
        (A::PaperClose, call("trade.position.close", json!({})), None),
        (
            A::PaperReverse,
            call("trade.position.reverse", json!({})),
            None,
        ),
        (A::LockNow, call("trade.lock.lock_now", json!({})), None),
        (A::ToggleDock, None, Some(WindowAct::ToggleDock)),
        (
            A::OpenIndicatorSettings(7),
            None,
            Some(WindowAct::OpenIndicatorSettings(7)),
        ),
        (A::OpenDiscipline, None, Some(WindowAct::Open("discipline"))),
        // Opens the Trading tab and presses the route list: its own arm.
        (A::OpenAccountList, None, None),
        (A::SaveWorkspace, None, None),
        (A::AddNative("native.ema"), None, None),
        (A::LoadOlderCandles, None, Some(WindowAct::LoadOlderCandles)),
    ];
    for (action, trade, act) in rows {
        let invoked = action.invoke().map(|call| (call.id, call.input));
        assert_eq!(invoked, trade, "{action:?} call");
        assert_eq!(action.window_act(), act, "{action:?} window act");
    }
}

#[test]
fn the_history_button_invokes_its_calls_and_older_candles_stay_a_window_act() {
    use quantick_control_wire::history::{CANCEL_COMMAND, LOAD_COMMAND};
    use serde_json::json;
    let reach = HistoryReach::Hours(2);
    let press = ToolbarAction::LoadHistory(reach);
    let press = press.invoke().expect("a press is a call");
    assert_eq!(
        (press.id, press.input),
        (LOAD_COMMAND.id, json!({ "reach": "hours:2" }))
    );
    let older = Some(WindowAct::LoadOlderCandles);
    assert_eq!(ToolbarAction::LoadOlderCandles.window_act(), older);
    let cancel = ToolbarAction::CancelHistory
        .invoke()
        .expect("a cancel is a call");
    assert_eq!((cancel.id, cancel.input), (CANCEL_COMMAND.id, json!({})));
}

/// The market button invokes the palette's call in switch mode, as an agent
/// would.
#[test]
fn the_market_button_invokes_the_switch_palette() {
    use quantick_control_wire::market_palette::show_palette;
    assert_eq!(
        ToolbarAction::SwitchMarket.invoke(),
        Some(show_palette(true))
    );
}

#[test]
fn the_history_button_names_its_target_and_cancels_a_run() {
    use quantick_sources::history_reach::ReachProgress;
    let tz = quantick_engine::civil::TzOffset::new(-180);
    let idle = HistoryButton {
        main: HistoryReach::Sessions(1),
        status: RunStatus::Idle,
        tz,
    };
    assert!(idle.label("clock", "cancel").ends_with("Yesterday"));
    // Thursday 2026-10-01 13:14 UTC is 10:14 at UTC-03:00.
    let loading = HistoryButton {
        status: RunStatus::Loading(ReachProgress {
            reach: HistoryReach::Sessions(5),
            oldest_ms: 1_790_860_440_000,
            sessions_reached: 2,
            traded_ms: 0,
            prints_pulled: 0,
            pages: 3,
        }),
        ..idle
    };
    let label = loading.label("clock", "cancel");
    assert!(
        label.starts_with("Loading 5 days\u{2026} back to Thu 10:14"),
        "{label}"
    );
    let queued = HistoryButton {
        status: RunStatus::Queued(HistoryReach::Hours(2)),
        ..idle
    };
    assert!(queued.label("clock", "cancel").starts_with("Queued +2 h"));
    assert!(
        quantick_session::HistoryPagingOff::NothingToPage
            .hover()
            .contains("only streams forward"),
        "and a feed that cannot page gets the other reason, not the run's"
    );
}

#[test]
fn the_history_button_loads_its_target_and_cancels_queued_or_running_work() {
    let button = HistoryButton {
        main: HistoryReach::Sessions(1),
        status: RunStatus::Idle,
        tz: quantick_engine::civil::TzOffset::new(-180),
    };
    assert_eq!(
        button.action(),
        Action::LoadHistory(HistoryReach::Sessions(1))
    );
    let queued = HistoryButton {
        status: RunStatus::Queued(HistoryReach::Hours(2)),
        ..button
    };
    assert_eq!(queued.action(), Action::CancelHistory);
    let running = HistoryButton {
        status: RunStatus::Loading(quantick_sources::history_reach::ReachProgress {
            reach: HistoryReach::Sessions(5),
            oldest_ms: 1_790_860_440_000,
            sessions_reached: 2,
            traded_ms: 0,
            prints_pulled: 0,
            pages: 3,
        }),
        ..button
    };
    assert_eq!(running.action(), Action::CancelHistory);
}
