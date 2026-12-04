//! The app's panes lent to `quantick_drawings::desk`, which keeps every pane's
//! drawings consistent with the market store; here only what reaches app-owned
//! state: the series a pane re-anchors on, the inline text editor, the replay
//! link a tab shows and the strategies watching a pane.

use super::{LayoutAdapter, facts_of, marks_of};
use crate::app::arrangement_host::ArrangementHost;
use crate::layouts::{DrawingKey, LayoutId};
use crate::pane::{ChartPane, PaneSide};
use crate::state::BarConfiguration;
use crate::surfaces::DrawingChromeSurface;
use crate::surfaces::drawing_chrome::DrawingChromeExt as _;
use crate::workspace_store::LayoutStore;
use quantick_drawings::PaneMarks;
use quantick_drawings::desk::{self, DeskPanes, PaneAt, PaneRead};
use quantick_stores::workspaces::WorkspaceBookStore;
use quantick_workspace::market_settings::DrawingScope;
use quantick_workspace::market_settings_store::MarketSettingsStore;
use std::time::Instant;

/// The panes, the chrome editing them and the workspace book naming their scope.
struct DeskPort<'a> {
    tabs: &'a mut ArrangementHost,
    book: &'a WorkspaceBookStore,
    drawing_chrome: &'a mut DrawingChromeSurface,
}

fn pane_at(tabs: &ArrangementHost, (tab, side): PaneAt) -> Option<&ChartPane> {
    tabs.by_id(tab)?.pane_at(side.index())
}

/// The market and role a pane's drawings belong to right now.
fn drawing_key(
    tabs: &ArrangementHost,
    book: &WorkspaceBookStore,
    store: &LayoutStore,
    (tab, side): PaneAt,
) -> Option<DrawingKey> {
    let pane = pane_at(tabs, (tab, side))?;
    let (venue, symbol) = LayoutAdapter::market_of(tabs.by_id(tab)?);
    let bars = (side != PaneSide::Flow).then(|| pane.series.bar_config());
    let asset = store.market().asset(venue, symbol);
    let layout = store.session().strip_layout_of(pane.layout_id());
    let scope = book.book().drawing_scope(tab, layout)?;
    Some(DrawingKey::of_pane(venue, asset, bars).in_scope(scope))
}

impl DeskPanes for DeskPort<'_> {
    type Bars = BarConfiguration;

    fn addresses(&self) -> impl Iterator<Item = PaneAt> + '_ {
        let tabs = self.tabs.iter_with_ids();
        tabs.flat_map(|(id, tab)| tab.panes().map(move |(_, side)| (id, side)))
    }
    fn pane(&self, at: PaneAt) -> Option<PaneRead<'_, BarConfiguration>> {
        let pane = pane_at(self.tabs, at)?;
        Some((&pane.drawings, &pane.layout, *pane.series.state.spec()))
    }
    fn marks(&mut self, (tab, side): PaneAt) -> Option<PaneMarks<'_, BarConfiguration>> {
        let pane = self.tabs.by_id_mut(tab)?.pane_at_mut(side.index())?;
        Some(marks_of(pane))
    }
    fn for_each_marks(&mut self, mut visit: impl FnMut(PaneMarks<'_, BarConfiguration>)) {
        for tab in self.tabs.iter_mut() {
            tab.panes_mut().for_each(|pane| visit(marks_of(pane)));
        }
    }
    fn gesture_in_flight(&self, at: PaneAt) -> bool {
        pane_at(self.tabs, at).is_some_and(|pane| facts_of(pane).gesture_in_flight)
    }
    /// The inline text editor commits to the set going out, and the
    /// inspector's undo baseline is dropped rather than recorded against
    /// another set's object. Other panes' edits are left alone.
    fn leave_gestures(&mut self, (tab, side): PaneAt) {
        if self.drawing_chrome.inline_edit_is_on(tab, side) {
            self.drawing_chrome.commit_inline_text(self.tabs);
        }
        self.drawing_chrome.drop_edit_baseline_on(tab, side);
    }
    fn reanchor(&mut self, (tab, side): PaneAt) {
        let Some(pane) = self
            .tabs
            .by_id_mut(tab)
            .and_then(|tab| tab.pane_at_mut(side.index()))
        else {
            return;
        };
        match pane.slots() {
            0 => pane.defer_reanchor(),
            slots => pane.reanchor_drawings(slots),
        }
    }
    fn shown_market(&self, tab: u64) -> Option<(&str, &str)> {
        self.tabs.by_id(tab).map(LayoutAdapter::market_of)
    }
    fn watched_by_strategy(&self, (tab, side): PaneAt) -> bool {
        let Some(tab) = self.tabs.by_id(tab) else {
            return false;
        };
        let pane = tab.pane_at(side.index());
        pane.is_some_and(|pane| tab.market.strategies.watching(pane.id) != 0)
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

impl LayoutAdapter<'_> {
    /// The market a tab's panes are showing: see `market_settings::shown_market`.
    pub(super) fn market_of(tab: &crate::tab::Tab) -> (&str, &str) {
        let recording = tab.link.replay.as_ref().map(|_| tab.symbol.as_str());
        let live = (tab.active.0.as_str(), tab.active.1.as_str());
        quantick_workspace::market_settings::shown_market(live, recording)
    }

    fn desk(&mut self) -> (DeskPort<'_>, &mut LayoutStore) {
        let (tabs, book) = (&mut *self.tabs, self.book);
        let drawing_chrome = &mut *self.drawing_chrome;
        let port = DeskPort {
            tabs,
            book,
            drawing_chrome,
        };
        (port, &mut *self.store)
    }

    /// See `quantick_drawings::desk::DeskPanes::drawing_key`.
    pub(super) fn drawing_key(&self, tab: u64, side: PaneSide) -> Option<DrawingKey> {
        drawing_key(self.tabs, self.book, self.store, (tab, side))
    }

    /// See `quantick_drawings::desk::bring_out`.
    pub(super) fn bring_out_drawings(&mut self, tab: u64, side: PaneSide) {
        let (mut panes, store) = self.desk();
        desk::bring_out(&mut panes, store, (tab, side), Instant::now());
    }

    /// See `quantick_drawings::desk::carry_roll`.
    pub(crate) fn carry_market_drawings(&mut self, feed: &str, from: &str, to: &str) -> usize {
        let (mut panes, store) = self.desk();
        desk::carry_roll(&mut panes, store, feed, from, to, Instant::now())
    }

    /// See `quantick_drawings::desk::follow_market_changes`.
    pub(in crate::app) fn follow_market_changes(&mut self) {
        let (mut panes, store) = self.desk();
        desk::follow_market_changes(&mut panes, store, Instant::now());
    }

    /// See `quantick_drawings::desk::persist_changed`.
    pub(in crate::app) fn persist_changed_drawings(&mut self) {
        let (mut panes, store) = self.desk();
        desk::persist_changed(&mut panes, store, Instant::now());
    }
}
