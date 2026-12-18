//! Headless read and write tab views lent by control-plane port families.

use quantick_session::tab::Tab;
use quantick_session::tab_shell::TabShell;
use quantick_sources::history_reach::HistoryReach;
use quantick_stores::config::AppConfig;
use quantick_workspace::arrangement::Arrangement;

use crate::market_tab;
use crate::tab_doors::TabHooks;

/// The tabs-and-panes read view: every accessor takes the view by value and
/// hands back the root's own borrow, so a projection keeps what it read for
/// as long as it holds the window.
pub struct TabReads<'a, S: TabShell> {
    tabs: &'a Arrangement<Tab<S>>,
    config: &'a AppConfig,
}

impl<S: TabShell> Clone for TabReads<'_, S> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<S: TabShell> Copy for TabReads<'_, S> {}

impl<'a, S: TabShell> TabReads<'a, S> {
    /// Build a read view over the workspace's tabs and config.
    #[must_use]
    pub fn new(tabs: &'a Arrangement<Tab<S>>, config: &'a AppConfig) -> Self {
        Self { tabs, config }
    }

    /// One tab by position, for a control capability that resolved an id.
    #[must_use]
    pub fn tab_at(self, index: usize) -> Option<&'a Tab<S>> {
        self.tabs.get(index)
    }

    #[must_use]
    pub fn tabs(self) -> &'a Arrangement<Tab<S>> {
        self.tabs
    }

    #[must_use]
    pub fn active_tab_index(self) -> usize {
        self.tabs.active_index()
    }

    #[must_use]
    pub fn config(self) -> &'a AppConfig {
        self.config
    }
}

/// The tabs-and-panes write view, for the cockpit tier: the tab or pane an
/// action changes. Each accessor consumes the view and hands back one borrow,
/// so an action names its target once.
pub struct TabsMut<'a, S: TabShell> {
    tabs: &'a mut Arrangement<Tab<S>>,
    config: &'a AppConfig,
    /// The window's main-click default, which every press sets.
    default_reach: &'a mut HistoryReach,
}

impl<'a, S: TabShell> TabsMut<'a, S> {
    /// Build a write view over the workspace's tabs, config, and default reach.
    pub fn new(
        tabs: &'a mut Arrangement<Tab<S>>,
        config: &'a AppConfig,
        default_reach: &'a mut HistoryReach,
    ) -> Self {
        Self {
            tabs,
            config,
            default_reach,
        }
    }

    /// Press History on one tab: the one press the toolbar and
    /// `feed.history.load` both make ([`market_tab::run_history`]).
    pub fn press_history(self, index: usize, reach: HistoryReach)
    where
        S: TabHooks,
    {
        if let Some(lent) = self.lend_tab(index) {
            market_tab::run_history(lent, quantick_session::HistoryAct::Press(reach));
        }
    }

    /// The toolbar's History press, on the active tab.
    pub fn press_active_history(self, reach: HistoryReach)
    where
        S: TabHooks,
    {
        let active = self.tabs.active_index();
        self.press_history(active, reach);
    }

    /// One tab beside the feed table and History default a call lends it.
    pub fn lend_tab(self, index: usize) -> Option<market_tab::LentTab<'a>>
    where
        S: TabHooks,
    {
        Some(market_tab::LentTab {
            tab: self.tabs.get_mut(index)?,
            config: self.config,
            history_default: self.default_reach,
        })
    }

    /// Fetch one more span of older venue candles on the active tab.
    pub fn load_older_candles(self) {
        let (active, tab_id) = (self.tabs.active_index(), self.tabs.active_id());
        let act = quantick_session::Act::LoadOlderCandles { tab_id };
        if let Some(tab) = self.tabs.get_mut(active) {
            tab.run_session(Some(self.config), act);
        }
    }

    /// The mutable twin of [`TabReads::tab_at`].
    pub fn tab_at_mut(self, index: usize) -> Option<&'a mut Tab<S>> {
        self.tabs.get_mut(index)
    }

    /// File what an action changed for each tab's asset now, so the next
    /// read reports it as the store holds it ([`Tab::sync_asset_bubbles`]).
    pub fn file_asset_bubbles(self) {
        self.tabs.iter_mut().for_each(Tab::sync_asset_bubbles);
    }
}
