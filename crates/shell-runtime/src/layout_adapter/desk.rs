//! The shell's panes lent to `quantick_drawings::desk`, which keeps every
//! pane's drawings consistent with the market store; here only what reaches
//! shell-owned state: the series a pane re-anchors on, the inline text editor
//! (through [`LayoutChrome`]), the replay link a tab shows and the strategies
//! watching a pane.

use quantick_chart::state::BarConfiguration;
use quantick_chart_interaction::pane::PaneSide;
use quantick_drawings::PaneMarks;
use quantick_drawings::desk::{DeskPanes, PaneAt, PaneRead};
use quantick_session::tab::Tab;
use quantick_session::tab_shell::TabShell;
use quantick_stores::workspaces::WorkspaceBookStore;
use quantick_ui_model::tab_layout::{PaneByAddress as _, market_of, marks_of};
use quantick_workspace::arrangement::Arrangement;
use quantick_workspace::layout_document::LayoutId;
use quantick_workspace::layout_store::LayoutStore;
use quantick_workspace::market_settings::{DrawingKey, DrawingScope};
use quantick_workspace::market_settings_store::MarketSettingsStore;

use super::LayoutChrome;

/// The panes, the chrome editing them and the workspace book naming their scope.
pub(super) struct DeskPort<'a, S: TabShell + 'static, C> {
    pub(super) tabs: &'a mut Arrangement<Tab<S>>,
    pub(super) book: &'a WorkspaceBookStore,
    pub(super) chrome: &'a mut C,
}

/// The market and role a pane's drawings belong to right now.
pub(super) fn drawing_key<S: TabShell + 'static>(
    tabs: &Arrangement<Tab<S>>,
    book: &WorkspaceBookStore,
    store: &LayoutStore,
    (tab, side): PaneAt,
) -> Option<DrawingKey> {
    let pane = tabs.pane_at((tab, side))?;
    let (venue, symbol) = market_of(tabs.by_id(tab)?);
    let bars = (side != PaneSide::Flow).then(|| pane.series.bar_config());
    let asset = store.market().asset(venue, symbol);
    let layout = store.session().strip_layout_of(pane.layout_id());
    let scope = book.book().drawing_scope(tab, layout)?;
    Some(DrawingKey::of_pane(venue, asset, bars).in_scope(scope))
}

impl<S: TabShell + 'static, C: LayoutChrome<S>> DeskPanes for DeskPort<'_, S, C> {
    type Bars = BarConfiguration;

    fn addresses(&self) -> impl Iterator<Item = PaneAt> + '_ {
        self.tabs.addresses()
    }
    fn pane(&self, at: PaneAt) -> Option<PaneRead<'_, BarConfiguration>> {
        let pane = self.tabs.pane_at(at)?;
        Some((&pane.drawings, &pane.layout, *pane.series.state.spec()))
    }
    fn marks(&mut self, at: PaneAt) -> Option<PaneMarks<'_, BarConfiguration>> {
        Some(marks_of(self.tabs.pane_at_mut(at)?))
    }
    fn for_each_marks(&mut self, mut visit: impl FnMut(PaneMarks<'_, BarConfiguration>)) {
        for tab in self.tabs.iter_mut() {
            tab.panes_mut().for_each(|pane| visit(marks_of(pane)));
        }
    }
    fn gesture_in_flight(&self, at: PaneAt) -> bool {
        self.tabs
            .pane_at(at)
            .is_some_and(|pane| pane.layout_facts().gesture_in_flight)
    }
    /// The inline text editor commits to the set going out; the inspector's
    /// undo baseline is dropped.
    fn leave_gestures(&mut self, (tab, side): PaneAt) {
        self.chrome.leave_inline_edit(self.tabs, tab, side);
    }
    fn reanchor(&mut self, at: PaneAt) {
        let Some(pane) = self.tabs.pane_at_mut(at) else {
            return;
        };
        match pane.slots() {
            0 => pane.defer_reanchor(),
            slots => pane.reanchor_drawings(slots),
        }
    }
    fn shown_market(&self, tab: u64) -> Option<(&str, &str)> {
        self.tabs.by_id(tab).map(market_of)
    }
    fn watched_by_strategy(&self, at: PaneAt) -> bool {
        let (Some(tab), Some(pane)) = (self.tabs.by_id(at.0), self.tabs.pane_at(at)) else {
            return false;
        };
        tab.core.market.strategies.watching(pane.id) != 0
    }
    fn drawing_scope(&self, tab: u64, layout: LayoutId) -> Option<DrawingScope> {
        self.book.book().drawing_scope(tab, layout)
    }
    fn drawing_key(&self, at: PaneAt, store: &LayoutStore) -> Option<DrawingKey> {
        drawing_key(self.tabs, self.book, store, at)
    }
    fn follow_lent_marks(&mut self, store: &MarketSettingsStore) {
        self.tabs
            .iter_mut()
            .for_each(|tab| tab.follow_lent_marks(store));
    }
}
