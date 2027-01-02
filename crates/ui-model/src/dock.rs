//! Catalog ownership of dock chrome; workspace retains every dock policy.
use quantick_workspace::dock::{Dock, DockTab, TicketSection, TicketSections};

/// The glyph of `tab` on the strip, from the icon font the window paints with.
#[must_use]
pub const fn tab_icon(tab: DockTab) -> &'static str {
    match tab {
        DockTab::Session => "\u{e792}",
        DockTab::Trading => "\u{e4ae}",
        DockTab::Trades => "\u{e3ec}",
        DockTab::Strategies => "\u{ea3a}",
        DockTab::Plugins => "\u{e596}",
    }
}

#[derive(Debug, Default)]
pub struct State {
    dock: Dock,
    ticket: TicketSections,
}
impl State {
    pub const fn visible(&self) -> bool {
        self.dock.visible()
    }
    pub const fn tab(&self) -> Option<DockTab> {
        self.dock.tab()
    }
    pub const fn width(&self, tab: DockTab) -> f32 {
        self.dock.width(tab)
    }
    pub const fn ticket(&self) -> TicketSections {
        self.ticket
    }
}
#[derive(Debug)]
pub enum Intent {
    ToggleVisible,
    Restore {
        visible: bool,
        tab: Option<DockTab>,
    },
    OpenTab(DockTab),
    /// A press on one of the Trading panel's rows.
    ToggleTicket(TicketSection),
    /// `dock.tab.open` naming a section: open it, or close all.
    ShowTicket(Option<TicketSection>),
    Collapse,
    Select(DockTab),
    RememberWidth {
        tab: DockTab,
        width: f32,
    },
}
/// Host outputs of the complete borrowed paper-panel pass.
#[derive(Default, Debug, PartialEq)]
pub struct PaperPanelEffects {
    /// The rail's bell was pressed: open the alert manager, or close its list.
    pub open_alerts: bool,
    pub close_replay: bool,
    pub navigate_to_trade: Option<(i64, i64)>,
    /// A picked row's trade, centred on quietly.
    pub centre_on_trade: Option<(i64, i64)>,
    pub journal_edit: Option<quantick_paper::report::session_edit::JournalEdit>,
    pub pick_trades_dir: bool,
    /// A press on the account route block.
    pub route: Option<quantick_paper::route::RoutePress>,
}
impl PaperPanelEffects {
    /// Take what a Trades-ledger gesture asked for; answers whether it opens
    /// the ticket, which is the dock's own move.
    pub fn ledger(&mut self, action: Option<crate::paper_report::LedgerAction>) -> bool {
        use crate::paper_report::LedgerAction::{Centre, Edit, Navigate, OpenTicket};
        match action {
            Some(Navigate(opened, closed)) => self.navigate_to_trade = Some((opened, closed)),
            Some(Centre(opened, closed)) => self.centre_on_trade = Some((opened, closed)),
            Some(Edit(edit)) => self.journal_edit = Some(edit),
            Some(OpenTicket) => return true,
            None => {}
        }
        false
    }
    /// Fold a later pass in: a set flag stays set, the first value wins.
    pub fn merge(&mut self, other: Self) {
        self.open_alerts |= other.open_alerts;
        self.close_replay |= other.close_replay;
        self.navigate_to_trade = self.navigate_to_trade.or(other.navigate_to_trade);
        self.centre_on_trade = self.centre_on_trade.or(other.centre_on_trade);
        self.journal_edit = self.journal_edit.take().or(other.journal_edit);
        self.pick_trades_dir |= other.pick_trades_dir;
        self.route = self.route.or(other.route);
    }

    /// The half that runs before the dock's late windows draw: the journal
    /// edit fans out to every account, then the replay browser opens. The
    /// edit is taken, so [`Self::finish`] never sees it again.
    pub fn begin(&mut self, host: &mut impl PaperPanelOpen) {
        if let Some(edit) = self.journal_edit.take() {
            host.apply_journal_edit(&edit);
        }
    }

    /// The half that runs after them: replay closes, the flow pane centres on
    /// the picked trade, the trades-folder picker opens, and what the ticket
    /// and strategy editor queued this frame is saved now, not at the next
    /// drain.
    pub fn finish(self, host: &mut impl PaperPanelSettle) {
        if self.close_replay {
            host.close_replay();
        }
        if let Some((opened, closed)) = self.navigate_to_trade {
            host.navigate_to_trade(opened, closed, true);
        } else if let Some((opened, closed)) = self.centre_on_trade {
            host.navigate_to_trade(opened, closed, false);
        }
        if self.pick_trades_dir {
            host.open_trades_dir_picker();
        }
        host.share_pending();
    }
}

/// What [`PaperPanelEffects::begin`] asks of the window.
pub trait PaperPanelOpen {
    /// Apply one journal edit to every account that holds the session.
    fn apply_journal_edit(&mut self, edit: &quantick_paper::report::session_edit::JournalEdit);
}

/// What [`PaperPanelEffects::finish`] asks of the window, on the active tab.
pub trait PaperPanelSettle {
    fn close_replay(&mut self);
    /// Centre the flow pane on the trade opened and closed at these times;
    /// `say_off_bars` toasts when its bars do not reach the fills.
    fn navigate_to_trade(&mut self, opened: i64, closed: i64, say_off_bars: bool);
    fn open_trades_dir_picker(&mut self);
    /// Persist the paper settings queued this frame.
    fn share_pending(&mut self);
}
pub struct Model;
impl crate::Model for Model {
    type State = State;
    type Intent = Intent;
    type Effects = ();
    fn update(state: &mut State, intent: Intent) {
        match intent {
            Intent::ToggleVisible => state.dock.toggle_visible(),
            Intent::Restore { visible, tab } => state.dock.restore(visible, tab),
            Intent::OpenTab(tab) => state.dock.open_tab(tab),
            Intent::ToggleTicket(section) => state.ticket.toggle(section),
            Intent::ShowTicket(section) => {
                state.dock.open_tab(DockTab::Trading);
                state.ticket.show(section);
            }
            Intent::Collapse => state.dock.collapse(),
            Intent::Select(tab) => state.dock.select(tab),
            Intent::RememberWidth { tab, width } => state.dock.remember_width(tab, width),
        }
    }
}
#[cfg(test)]
#[path = "dock/tests.rs"]
mod tests;

/// Catalog-owner operations use the same intents as the native view.
impl<V, E> crate::Adapter<Model, V, E> {
    pub fn visible(&self) -> bool {
        self.model_state.visible()
    }
    pub fn tab(&self) -> Option<DockTab> {
        self.model_state.tab()
    }
    pub fn toggle_visible(&mut self) {
        self.update(Intent::ToggleVisible);
    }
    /// Show the dock with its panel collapsed, leaving the edge to a manager.
    pub fn reveal_collapsed(&mut self) {
        if !self.visible() {
            self.toggle_visible();
        }
        self.update(Intent::Collapse);
    }
    pub fn restore(&mut self, visible: bool, tab: Option<DockTab>) {
        self.update(Intent::Restore { visible, tab });
    }
    pub fn open_tab(&mut self, tab: DockTab) {
        self.update(Intent::OpenTab(tab));
    }
    pub fn show_ticket(&mut self, section: Option<TicketSection>) {
        self.update(Intent::ShowTicket(section));
    }
}
