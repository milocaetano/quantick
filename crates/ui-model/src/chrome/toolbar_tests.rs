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
fn each_trade_and_window_button_names_its_command_or_call_and_no_other_action_does() {
    use ToolbarAction as A;
    use serde_json::json;
    let [rules, lock_now] = day_card_acts();
    let call = |id: &'static str, input| Some((id, input));
    let market = |side| {
        call(
            "trade.order.place",
            json!({ "side": side, "kind": "market" }),
        )
    };
    let rows = [
        (A::PaperBuy, market("buy")),
        (A::PaperSell, market("sell")),
        (A::PaperClose, call("trade.position.close", json!({}))),
        (A::PaperReverse, call("trade.position.reverse", json!({}))),
        (A::LampAct(lock_now), call("trade.lock.lock_now", json!({}))),
        (A::ToggleDock, call("dock.toggle", json!({}))),
        (
            A::OpenIndicatorSettings(7),
            call("indicator.settings.open", json!({ "slot": "7" })),
        ),
        (
            A::LampAct(rules),
            call("window.open", json!({ "id": "discipline" })),
        ),
        // Opens the Trading tab and presses the route list: its own arm.
        (A::OpenAccountList, None),
        (A::SaveWorkspace, None),
        (A::AddNative("native.ema"), None),
        (
            A::LoadOlderCandles,
            call("feed.candles.load_older", json!({})),
        ),
    ];
    for (action, call) in rows {
        let named = action.invoke().map(|call| (call.id, call.input));
        assert_eq!(named, call, "{action:?} call");
    }
    let lock = quantick_control_handlers::trade_lock::lock_now();
    assert_eq!(A::LampAct(lock_now).invoke(), Some(lock));
}

/// The trading lock's day card's buttons: its window, and Lock now.
fn day_card_acts() -> [Act; 2] {
    use quantick_paper::trading_lock::{LockMode, Preset};
    let rules = Preset::Standard.rules(LockMode::Refuse);
    let report = crate::discipline::tests::lock(&rules, "").report();
    let lamp = crate::lamps::lamps_tests::lamp_of(&report, "").expect("rules on");
    let acts = lamp.card.expect("a card").acts;
    acts.try_into().expect("two buttons")
}

#[test]
fn a_refused_lock_or_older_candles_press_is_toasted_and_a_trade_is_the_desks() {
    use ToolbarAction as A;
    let [rules, lock_now] = day_card_acts();
    for (action, toasts) in [
        (A::LampAct(lock_now), true),
        (A::LampAct(rules), false),
        (A::LoadOlderCandles, true),
        (A::PaperBuy, false),
        (A::ToggleDock, false),
    ] {
        assert_eq!(action.toasts_refusal(), toasts, "{action:?}");
    }
}

#[test]
fn the_history_button_invokes_its_calls() {
    use quantick_control_wire::history::{CANCEL_COMMAND, LOAD_COMMAND};
    use serde_json::json;
    let reach = HistoryReach::Hours(2);
    let press = ToolbarAction::LoadHistory(reach);
    let press = press.invoke().expect("a press is a call");
    assert_eq!(
        (press.id, press.input),
        (LOAD_COMMAND.id, json!({ "reach": "hours:2" }))
    );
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
