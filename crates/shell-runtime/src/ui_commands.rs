//! Execute typed [`UiCommand`]s from `ui-model` against `control-handlers`.
//!
//! Contract: every UI surface sends one [`UiCommand`] into
//! [`UiCommandPort`]; [`execute`] translates it into the matching
//! `quantick_control_handlers` call over any host implementing
//! [`UiCommandHost`].
//! Owner: `quantick-shell-runtime`.

use crate::workspace_owners::WorkspaceHand;
use quantick_chart_interaction::{pane::PaneSide, quick_range::PlaceRequest};
use quantick_control::error::ControlError;
use quantick_control_handlers::{
    JournalAccess,
    alerts::{self, AlertsHost},
    annotate,
    canvas::CanvasHost,
    contract_roll::{self, Settled},
    desk::{self, DeskHost},
    layout::LayoutHost,
    market_palette,
    market_switch::SwitchHost,
    market_tab::run_history,
    notify::{AttentionHost, NotifyAccess},
    orderflow_settings::OrderflowSettingsHost,
    recovery, script_alarms,
    strategy_describe::StrategyDescribeHost,
    strategy_desk::{self, StrategyDeskHost},
    trade::PaperHost,
    trade_kill,
    window_act::WindowHost,
    workspace_book::{self, Journal},
};
use quantick_control_wire::recovery::RecoveryResult;
use quantick_session::{
    prompt::Prompt,
    workspace_menu::{WorkspaceCommand, WorkspaceMenuState},
};
use quantick_stores::{
    market_list::{MarketSnapshot, PaletteIntent},
    script_alarms::ScriptAlarmEntry,
};
use quantick_ui_model::{
    HandCall,
    command::{UiCommand, UiCommandPort},
    error::ModelError,
};

/// Any host capable of executing UI commands through `control-handlers`.
pub trait UiCommandHost:
    WindowHost
    + SwitchHost
    + CanvasHost
    + StrategyDeskHost
    + AttentionHost
    + AlertsHost
    + LayoutHost
    + DeskHost
    + PaperHost
    + OrderflowSettingsHost
    + StrategyDescribeHost
    + WorkspaceHand
{
}

impl<
    T: WindowHost
        + SwitchHost
        + CanvasHost
        + StrategyDeskHost
        + AttentionHost
        + AlertsHost
        + LayoutHost
        + DeskHost
        + PaperHost
        + OrderflowSettingsHost
        + StrategyDescribeHost
        + WorkspaceHand
        + ?Sized,
> UiCommandHost for T
{
}

/// Execute one [`UiCommand`] against `control-handlers` over `host`.
///
/// # Errors
/// Returns any refusal or unavailability reported by the underlying handler.
pub fn execute<H: UiCommandHost + ?Sized>(
    host: &mut H,
    command: UiCommand,
) -> Result<bool, ControlError> {
    match command {
        UiCommand::Window(act) => Ok(host.surfaces().act(act)),
        UiCommand::ShowMarketPalette(input) => {
            market_palette::show(host, &input.query, input.switch)?;
            Ok(true)
        }
        UiCommand::Canvas(command) => host.act_on_canvas(command).map(|result| result.changed),
        UiCommand::StrategyDesk(sent) => {
            strategy_desk::send_by_hand(host, sent);
            Ok(true)
        }
        UiCommand::OpenAlerts => {
            host.alerts()
                .alert_open()
                .map_err(|error| ControlError::invalid_request(error.words()))?;
            Ok(true)
        }
        UiCommand::ShowToast(note) => {
            host.attention().show_toast(note);
            Ok(true)
        }
        UiCommand::ApplyLayoutPreset(id) => {
            let preset = quantick_workspace::canvas::preset(id).ok_or_else(|| {
                ControlError::invalid_request(format!("unknown layout preset: {id}"))
            })?;
            let index = host.active_tab_index();
            let changed = host
                .layout()
                .layout_tab(index)
                .is_some_and(|tab| tab.pick_preset(preset));
            Ok(changed)
        }
        UiCommand::MoveContextChart { from, to } => {
            let tab = host.tab_id_at(host.active_tab_index());
            Ok(host.layout().move_context_pane(tab, from, to))
        }
        UiCommand::Desk(act) => {
            let mut desk = host.desk().ok_or_else(desk::unavailable)?;
            Ok(desk.act(act))
        }
        UiCommand::Trade(command) => {
            let mut paper = host.paper();
            // The trader's hand, fanned out to every venue rather than one desk.
            if let quantick_session::paper::TradeCommand::Kill { on } = command {
                let trader = quantick_paper::route::Actor::Trader;
                return trade_kill::kill(&mut *paper, on, trader).map(|()| true);
            }
            let Some(desk) = paper.active_desk_mut() else {
                return Ok(false);
            };
            Ok(!desk.execute(command).events.is_empty())
        }
        UiCommand::OpenOrderFlowPanel(section) => {
            let tab = host.tab_id_at(host.active_tab_index());
            host.panel_owner().panel_seat(tab)?.open(Some(section))
        }
        UiCommand::DescribeStrategy(command) => {
            host.describe(command)?;
            Ok(true)
        }
        UiCommand::Settings(act) => {
            let mut desk = host.desk().ok_or_else(desk::unavailable)?;
            desk.settle(act)?;
            Ok(true)
        }
        UiCommand::Workspace(command) => {
            host.workspace_row(command);
            Ok(true)
        }
        UiCommand::History(act) => {
            let lent = host.market_tab_mut(host.active_tab_index());
            Ok(lent.map(|lent| run_history(lent, act)).is_some())
        }
    }
}

/// Read the listed markets snapshot for the market palette surface.
pub fn listed_markets<H: UiCommandHost + ?Sized>(host: &mut H) -> MarketSnapshot {
    host.listed_markets()
}

/// Settle one market-palette intent against `host`, translating any refusal
/// into a [`ModelError`] for the palette surface.
///
/// # Errors
/// Returns the refusal the palette displays under its input field.
pub fn settle_market_palette<H: UiCommandHost + ?Sized>(
    host: &mut H,
    intent: PaletteIntent,
) -> Result<Option<String>, ModelError> {
    market_palette::settle(host, intent).map_err(|refusal| ModelError::host(refusal.to_string()))
}

/// Settle pending automatic contract rolls across every open tab on `host`.
pub fn settle_auto_rolls<H: UiCommandHost + ?Sized>(host: &mut H) -> Settled {
    contract_roll::settle_auto_rolls(host)
}

/// Encode one surface [`HandCall`] as its capability id and wire JSON input.
#[must_use]
pub fn hand_call(call: &HandCall) -> (&'static str, serde_json::Value) {
    match call {
        HandCall::Alert(command) => alerts::call(command),
    }
}

/// Serialize a quick-range gesture on `side` into the annotate capability's
/// wire JSON input.
#[must_use]
pub fn quick_range_input(request: &PlaceRequest, side: PaneSide) -> Option<serde_json::Value> {
    annotate::quick_range_input(request, annotate::annotated_side(side))
}

/// If `menu` has an active close or switch prompt, ask the caller for the
/// chosen button index and return the resulting [`WorkspaceCommand`].
pub fn answer_workspace_prompt(
    menu: &WorkspaceMenuState,
    ask: impl FnOnce(&Prompt) -> Option<usize>,
) -> Option<WorkspaceCommand> {
    let prompt = workspace_book::menu_prompt(menu)?;
    let chosen = ask(&prompt)?;
    workspace_book::prompt_answer(menu, chosen)
}

/// A hand-triggered frame event written to the control journal.
pub enum HandJournal<'a> {
    /// A feed reload triggered from the offline popup.
    Reload(&'a RecoveryResult),
    /// Script alarms delivered during this frame.
    ScriptAlarms(&'a [ScriptAlarmEntry]),
}

/// Record one hand-triggered frame event in `journal`.
pub fn record_hand_event<A: NotifyAccess + JournalAccess>(
    journal: Journal<'_, A>,
    event: HandJournal<'_>,
) -> std::iter::Empty<String> {
    match event {
        HandJournal::Reload(reloaded) => recovery::journal_reload(journal, reloaded),
        HandJournal::ScriptAlarms(scripts) => script_alarms::journal(journal, scripts),
    }
}

/// Adapts any [`UiCommandHost`] into a [`UiCommandPort`].
pub struct CommandExecutor<'a, H: UiCommandHost + ?Sized>(pub &'a mut H);

/// Borrow `host` as a [`UiCommandPort`].
pub fn commands<H: UiCommandHost + ?Sized>(host: &mut H) -> CommandExecutor<'_, H> {
    CommandExecutor(host)
}

impl<H: UiCommandHost + ?Sized> UiCommandPort for CommandExecutor<'_, H> {
    fn send(&mut self, command: UiCommand) -> Result<bool, ControlError> {
        execute(self.0, command)
    }
}

#[cfg(test)]
#[path = "ui_commands_tests.rs"]
mod ui_commands_tests;
