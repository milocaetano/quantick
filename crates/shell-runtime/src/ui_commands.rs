//! Execute typed [`UiCommand`]s from `ui-model` against `control-handlers`.
//!
//! Contract: a trade is the one act a surface still sends as a [`UiCommand`],
//! in one line through [`execute`]; every other act is a call sent through
//! [`crate::hand_calls`].
//! Owner: `quantick-shell-runtime`.

use quantick_control::error::ControlError;
use quantick_control_handlers::{
    JournalAccess,
    contract_roll::{self, Settled},
    lend::Lend,
    market_palette::{self, MarketPalette},
    market_tab::MarketTabHost,
    notify::NotifyAccess,
    recovery, script_alarms,
    trade::PaperHost,
    trade_kill,
    workspace_book::{self, Journal},
};
use quantick_control_wire::recovery::RecoveryResult;
use quantick_session::{
    prompt::Prompt,
    workspace_menu::{WorkspaceCommand, WorkspaceMenuState},
};
use quantick_stores::{market_list::MarketSnapshot, script_alarms::ScriptAlarmEntry};
use quantick_ui_model::command::UiCommand;

/// Execute one [`UiCommand`] against `control-handlers` over `host`.
///
/// # Errors
/// Returns any refusal or unavailability reported by the underlying handler.
pub fn execute<H: PaperHost + ?Sized>(
    host: &mut H,
    command: UiCommand,
) -> Result<bool, ControlError> {
    match command {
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
    }
}

/// Read the listed markets snapshot for the market palette surface.
pub fn listed_markets<H: Lend<MarketPalette> + ?Sized>(host: &mut H) -> MarketSnapshot {
    market_palette::listed_markets(host)
}

/// Settle pending automatic contract rolls across every open tab on `host`.
pub fn settle_auto_rolls<H: MarketTabHost + ?Sized>(host: &mut H) -> Settled {
    contract_roll::settle_auto_rolls(host)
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

#[cfg(test)]
#[path = "ui_commands_tests.rs"]
mod ui_commands_tests;
