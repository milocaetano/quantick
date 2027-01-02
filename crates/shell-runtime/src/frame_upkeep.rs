//! The window's reads and settles over `control-handlers` that are not
//! calls: the market list, automatic rolls, workspace prompts, the
//! frame's hand journal and the tabs no window shows.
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
use quantick_paper::account::AccountNotice;
use quantick_session::{
    pane_live_trade::PrintPaper,
    paper::TabPaper,
    prompt::Prompt,
    tab::Tab,
    tab_shell::TabShell,
    workspace_menu::{WorkspaceCommand, WorkspaceMenuState},
};
use quantick_stores::{
    config::AppConfig, market_list::MarketSnapshot, script_alarms::ScriptAlarmEntry,
};
use quantick_ui_model::toast::pick_settlement;
use quantick_workspace::arrangement::Arrangement;

use crate::paper_account::PaperAccount;

/// Read the listed markets snapshot for the market palette surface.
pub fn listed_markets<H: Lend<MarketPalette> + ?Sized>(host: &mut H) -> MarketSnapshot {
    market_palette::listed_markets(host)
}

/// The list the palette surface draws this frame: none while it is closed and
/// no hook asks. With the palette open on `query`, what the plugins say of it;
/// closed, the search ends, unless the replay page's field is asking it.
pub fn palette_markets<H: Lend<MarketPalette> + ?Sized>(
    host: &mut H,
    hooks_pending: bool,
    query: Option<&str>,
    field_open: bool,
) -> Option<MarketSnapshot> {
    if query.is_none() && !field_open {
        quantick_feed::plugin_search::close();
    }
    let mut listed = (hooks_pending || query.is_some()).then(|| listed_markets(host))?;
    if let Some(query) = query {
        let opened = std::mem::take(&mut listed.extras.opened);
        listed.extras = host.lend().search_markets(query, false);
        listed.extras.opened = opened;
    }
    Some(listed)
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

/// The tab each window shows; none after a tick that `painted` no window.
#[must_use]
pub fn shown_tabs<S: TabShell>(tabs: &Arrangement<Tab<S>>, painted: bool) -> Vec<u64> {
    let windows = tabs.windows().windows().iter().filter(|_| painted);
    windows.map(|window| window.selected().0).collect()
}

/// Cancels for the disarmed bots of the tabs no window shows.
pub fn clean_up_unshown_strategies<S: TabShell>(tabs: &mut Arrangement<Tab<S>>, painted: bool) {
    let shown = shown_tabs(tabs, painted);
    for (id, tab) in tabs.iter_with_ids_mut() {
        if !shown.contains(&id) {
            tab.apply_strategy_cleanup();
        }
    }
}

/// Reconnect every tab whose data plugin died and whose wait is over.
pub fn reconnect_dead_plugins<S: TabShell>(
    tabs: &mut Arrangement<Tab<S>>,
    config: &AppConfig,
    now_ms: i64,
) {
    for tab in tabs.iter_mut() {
        tab.reconnect_dead_plugin(config, now_ms, &mut S::spawn_live);
    }
}

/// Observe the connection of every tab `include` names by position that is
/// due: the ones nobody is looking at.
pub fn observe_connections<S: TabShell>(
    tabs: &mut Arrangement<Tab<S>>,
    config: &AppConfig,
    now_ms: i64,
    include: impl Fn(usize) -> bool,
) {
    for (index, tab) in tabs.iter_mut().enumerate() {
        if include(index) && tab.core.connection.background_due(now_ms) {
            let stall = tab.stall_at(config, now_ms);
            tab.observe_connection(config, now_ms, stall.as_ref());
        }
    }
}

/// Settle one paper panel's per-frame handshakes, for every tab and not only
/// the one shown: the dock-hover link is cleared (the chart has read it), an
/// open report re-reads a close the journal took since, and a finished export
/// or import lands wherever the trader is looking.
pub fn settle_panel(paper: &mut TabPaper<PaperAccount>) {
    paper.desk.gesture.hovered_order = None;
    paper.account_mut().settle();
}

/// Settle the paper panel of every tab `include` names: what the watched tab
/// and the first other one have to say.
pub fn settle_paper<S>(
    tabs: &mut Arrangement<Tab<S>>,
    include: impl Fn(u64) -> bool,
) -> (Option<AccountNotice>, Option<AccountNotice>)
where
    S: TabShell<Desk: PrintPaper<Account = PaperAccount>>,
{
    let active = tabs.active_index();
    let settled = tabs
        .iter_with_ids_mut()
        .enumerate()
        .filter(|(_, (id, _))| include(*id))
        .filter_map(|(index, (_, tab))| {
            settle_panel(&mut tab.paper);
            let now = tab.core.now;
            // Every other order goes from the chart with the focus.
            let sent = tab
                .paper
                .take_sent_from()
                .and_then(|pane| tab.pane_at(pane));
            let chart = sent.unwrap_or_else(|| tab.focused_pane()).id;
            let shown = (index == active).then_some(chart);
            tab.paper.settle_lock_words(now.at, now.wall_ms, shown);
            let notice = tab.paper.take_notice()?;
            Some((index, tab.core.symbol.as_str(), notice))
        });
    pick_settlement(active, settled)
}
