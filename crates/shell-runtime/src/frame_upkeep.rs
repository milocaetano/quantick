//! The window's reads and settles over `control-handlers` that are not
//! calls: the market list, automatic rolls, workspace prompts and the
//! frame's hand journal.
//!
//! Contract: an act by hand is a call sent through [`crate::hand_calls`];
//! nothing here sends one.
//! Owner: `quantick-shell-runtime`.

use quantick_control_handlers::{
    JournalAccess,
    contract_roll::{self, Settled},
    lend::Lend,
    market_palette::{self, MarketPalette},
    market_tab::MarketTabHost,
    recovery, script_alarms,
    workspace_book::{self, Journal},
};
use quantick_control_wire::recovery::RecoveryResult;
use quantick_session::{
    prompt::Prompt,
    workspace_menu::{WorkspaceCommand, WorkspaceMenuState},
};
use quantick_stores::{market_list::MarketSnapshot, script_alarms::ScriptAlarmEntry};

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
pub fn record_hand_event<A: JournalAccess>(
    journal: Journal<'_, A>,
    event: HandJournal<'_>,
) -> std::iter::Empty<String> {
    match event {
        HandJournal::Reload(reloaded) => recovery::journal_reload(journal, reloaded),
        HandJournal::ScriptAlarms(scripts) => script_alarms::journal(journal, scripts),
    }
}
