//! Tab and alert views lent by the control-plane port families.

use quantick_control_handlers::market_tab;
use quantick_shell_runtime::metrics::instant_now;
use quantick_sources::history_reach;
use quantick_stores::config::AppConfig;

use crate::app::arrangement_host::ArrangementHost;
use crate::shell::Tab;

/// The tabs-and-panes read view: every accessor takes the view by value and
/// hands back the root's own borrow, so a projection keeps what it read for
/// as long as it holds the window.
#[derive(Clone, Copy)]
pub(crate) struct TabReads<'a> {
    tabs: &'a ArrangementHost,
    config: &'a AppConfig,
}

impl<'a> TabReads<'a> {
    /// The view over the window's own roots. The window's adapter builds it,
    /// and so does a test's fake window over roots it owns.
    pub(crate) fn new(tabs: &'a ArrangementHost, config: &'a AppConfig) -> Self {
        Self { tabs, config }
    }

    /// One tab by position, for a control capability that resolved an id.
    pub(crate) fn tab_at(self, index: usize) -> Option<&'a Tab> {
        self.tabs.get(index)
    }

    pub(crate) fn tabs(self) -> &'a ArrangementHost {
        self.tabs
    }

    pub(crate) fn active_tab_index(self) -> usize {
        self.tabs.active_index()
    }

    pub(crate) fn config(self) -> &'a AppConfig {
        self.config
    }
}

/// The tabs-and-panes write view, for the cockpit tier: the tab or pane an
/// action changes. Each accessor consumes the view and hands back one borrow,
/// so an action names its target once.
pub(crate) struct TabsMut<'a> {
    tabs: &'a mut ArrangementHost,
    config: &'a AppConfig,
    /// The window's main-click default, which every press sets.
    default_reach: &'a mut history_reach::HistoryReach,
}

impl<'a> TabsMut<'a> {
    /// The view over the window's own roots, as [`TabReads::new`].
    pub(crate) fn new(
        tabs: &'a mut ArrangementHost,
        config: &'a AppConfig,
        default_reach: &'a mut history_reach::HistoryReach,
    ) -> Self {
        Self {
            tabs,
            config,
            default_reach,
        }
    }

    /// Press History on one tab: the one press the toolbar and
    /// `feed.history.load` both make ([`market_tab::run_history`]).
    pub(crate) fn press_history(self, index: usize, reach: history_reach::HistoryReach) {
        if let Some(lent) = self.lend_tab(index) {
            market_tab::run_history(lent, quantick_session::HistoryAct::Press(reach));
        }
    }

    /// The toolbar's History press, on the active tab.
    pub(crate) fn press_active_history(self, reach: history_reach::HistoryReach) {
        let active = self.tabs.active_index();
        self.press_history(active, reach);
    }

    /// One tab beside the feed table and History default a call lends it.
    pub(crate) fn lend_tab(self, index: usize) -> Option<market_tab::LentTab<'a>> {
        Some(market_tab::LentTab {
            tab: self.tabs.get_mut(index)?,
            config: self.config,
            history_default: self.default_reach,
        })
    }

    /// Fetch one more span of older venue candles on the active tab.
    pub(crate) fn load_older_candles(self) {
        let (active, tab_id) = (self.tabs.active_index(), self.tabs.active_id());
        let act = quantick_session::Act::LoadOlderCandles { tab_id };
        if let Some(tab) = self.tabs.get_mut(active) {
            tab.run_session(Some(self.config), act);
        }
    }

    /// The mutable twin of [`TabReads::tab_at`].
    pub(crate) fn tab_at_mut(self, index: usize) -> Option<&'a mut Tab> {
        self.tabs.get_mut(index)
    }

    /// File what an action changed for each tab's asset now, so the next
    /// read reports it as the store holds it ([`Tab::sync_asset_bubbles`]).
    pub(crate) fn file_asset_bubbles(self) {
        self.tabs.iter_mut().for_each(Tab::sync_asset_bubbles);
    }
}

/// The three channels the assistant answers on: its popup, the window's
/// acknowledgement toast, and the attention sound.
pub(crate) struct Alerts<'a> {
    surfaces: &'a mut crate::surfaces::Surfaces,
    audio: &'a mut crate::app::replay_and_history::AlertState,
}

impl<'a> Alerts<'a> {
    /// The view over the window's own roots, as [`TabReads::new`].
    pub(super) fn new(
        surfaces: &'a mut crate::surfaces::Surfaces,
        audio: &'a mut crate::app::replay_and_history::AlertState,
    ) -> Self {
        Self { surfaces, audio }
    }
}

impl quantick_control_handlers::notify::Attention for Alerts<'_> {
    fn show_popup(&mut self, popup: quantick_control_wire::notify::AgentPopup) {
        self.surfaces
            .update(crate::surfaces::HostIntent::AgentPopup(Box::new(
                quantick_ui_model::agent_popup::Intent::Show(popup),
            )));
    }

    fn show_toast(&mut self, message: String) {
        crate::surfaces::toast::note(&mut self.surfaces.toast, message, instant_now());
    }

    fn sound_alert(&mut self) -> Option<String> {
        self.audio
            .alerts
            .play(&[quantick_strategy::sound::Cue::default()])
            .err()
            .map(ToOwned::to_owned)
    }
}
