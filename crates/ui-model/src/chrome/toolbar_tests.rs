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
    let market = |side| Some(TradeCommand::Market { side });
    let rows = [
        (A::PaperBuy, market(Side::Buy), None),
        (A::PaperSell, market(Side::Sell), None),
        (A::PaperClose, Some(TradeCommand::Close), None),
        (A::PaperReverse, Some(TradeCommand::Reverse), None),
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
        assert_eq!(action.trade_command(), trade, "{action:?} trade");
        assert_eq!(action.window_act(), act, "{action:?} window act");
    }
}

#[test]
fn a_history_press_and_a_window_act_are_ui_commands_and_a_row_is_not() {
    use crate::command::UiCommand;
    let reach = HistoryReach::Hours(2);
    let press = UiCommand::History(quantick_session::HistoryAct::Press(reach));
    assert_eq!(ToolbarAction::LoadHistory(reach).ui_command(), Some(press));
    assert_eq!(ToolbarAction::SaveWorkspace.ui_command(), None);
    assert_eq!(ToolbarAction::LoadOlderCandles.ui_command(), None);
    let older = Some(WindowAct::LoadOlderCandles);
    assert_eq!(ToolbarAction::LoadOlderCandles.window_act(), older);
    let cancel = UiCommand::History(quantick_session::HistoryAct::Cancel);
    assert_eq!(ToolbarAction::CancelHistory.ui_command(), Some(cancel));
}

/// The market button invokes the palette's call in switch mode, as an agent
/// would; it is no UI command.
#[test]
fn the_market_button_invokes_the_switch_palette() {
    use quantick_control_wire::market_palette::show_palette;
    assert_eq!(
        ToolbarAction::SwitchMarket.invoke(),
        Some(show_palette(true))
    );
    assert_eq!(ToolbarAction::SwitchMarket.ui_command(), None);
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
