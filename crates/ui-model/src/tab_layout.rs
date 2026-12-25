//! The session's tabs as the layout ports read and write them, over any
//! shell: the panes by address, the layout reads the strip, the menus and the
//! control plane answer from, and the panes lent to
//! [`crate::indicator_layout`] and the indicator registry.
//!
//! Contract: a pane is read and written through its [`PaneCore`], reached by
//! [`StackPane`]; nothing here sees what the window paints. Owner:
//! `quantick_ui_model`; the window lends its tabs and the layout store.

use std::ops::{Deref, DerefMut};

use quantick_backpressure::worker::WorkerThreads;
use quantick_chart::geometry::PixelRect;
use quantick_chart::indicator_registry::{IndicatorViewHost, TabSlot};
use quantick_chart::indicator_session::{IndicatorCommand, SlotId};
use quantick_chart::indicator_views::{IndicatorView, IndicatorViews};
use quantick_chart::state::BarConfiguration;
use quantick_chart_interaction::pane::PaneSide;
use quantick_drawings::PaneMarks;
use quantick_session::pane_core::{PaneCore, PaneFlow};
use quantick_session::pane_stack::StackPane;
use quantick_session::tab::Tab;
use quantick_session::tab_shell::TabShell;
use quantick_workspace::arrangement::Arrangement;
use quantick_workspace::canvas_layout::MAX_CANVAS_PANES;
use quantick_workspace::layout_document::{LayoutBook, LayoutId};
use quantick_workspace::layout_store::LayoutStore;
use quantick_workspace::lifetime::WorkspaceId;
use smallvec::SmallVec;

use crate::indicator_layout::{self, IndicatorPanes, PaneAt, PaneRead, PaneReads};
use crate::indicator_manager::ScriptLibraryHost;
use crate::layout_ops::LayoutPaneRead;
use crate::layout_strip::PaneStrip;

/// The panes by address: the one listing and lookup every port over the
/// tabs (indicators, drawings, layouts) lends.
///
/// Lookup through `Tab::pane_at`, never `Tab::pane`: the latter answers a
/// context slot the stack does not have with the *flow* pane, so a bad
/// address would silently retarget an indicator, a drawing set or a layout
/// onto the wrong chart instead of being refused.
pub trait PaneByAddress {
    type Pane;
    /// Every pane there is, tab by tab, flow first per tab.
    fn addresses(&self) -> impl Iterator<Item = PaneAt> + '_;
    fn pane_at(&self, at: PaneAt) -> Option<&Self::Pane>;
    fn pane_at_mut(&mut self, at: PaneAt) -> Option<&mut Self::Pane>;
}

impl<S: TabShell> PaneByAddress for Arrangement<Tab<S>> {
    type Pane = S::Pane;
    fn addresses(&self) -> impl Iterator<Item = PaneAt> + '_ {
        let tabs = self.iter_with_ids();
        tabs.flat_map(|(id, tab)| tab.panes().map(move |(_, side)| (id, side)))
    }
    fn pane_at(&self, (tab, side): PaneAt) -> Option<&S::Pane> {
        self.by_id(tab)?.pane_at(side.index())
    }
    fn pane_at_mut(&mut self, (tab, side): PaneAt) -> Option<&mut S::Pane> {
        self.by_id_mut(tab)?.pane_at_mut(side.index())
    }
}

/// A pane's side of the market store (see `quantick_drawings::PaneMarks`).
pub fn marks_of<P: StackPane>(pane: &mut P) -> PaneMarks<'_, BarConfiguration> {
    let core = pane.core_mut();
    let now = *core.series.state.spec();
    let (drawings, layout) = (&mut core.drawings, &mut core.layout);
    let rule = BarConfiguration::to_config_string;
    PaneMarks {
        drawings,
        layout,
        now,
        rule,
    }
}

/// A pane as `quantick_ui_model::layout_ops` reads it.
pub fn layout_pane<P: StackPane>(pane: &P) -> LayoutPaneRead<'_, BarConfiguration> {
    let core = pane.core();
    LayoutPaneRead {
        id: core.id,
        layout: &core.layout,
        facts: core.layout_facts(),
        drawings: &core.drawings,
    }
}

/// The market a tab's panes are showing: see `market_settings::shown_market`.
pub fn market_of<S: TabShell>(tab: &Tab<S>) -> (&str, &str) {
    let recording = tab.link.replay.as_ref().map(|_| tab.core.symbol.as_str());
    let live = (tab.core.active.0.as_str(), tab.core.active.1.as_str());
    quantick_workspace::market_settings::shown_market(live, recording)
}

/// Read-only layout projection over the tabs and the layout store.
pub struct LayoutRead<'a, S: TabShell> {
    pub tabs: &'a Arrangement<Tab<S>>,
    pub store: &'a LayoutStore,
}

impl<'a, S: TabShell + 'static> LayoutRead<'a, S> {
    /// A drawing gesture in flight on a pane holding `from`'s or `to`'s marks.
    pub fn drawing_gesture_on(&self, feed: &str, from: &str, to: &str) -> bool {
        self.tabs.iter().any(|tab| {
            tab.panes().any(|(pane, _)| {
                pane.drawings.in_gesture() && pane.layout.holds_marks_of(feed, [from, to])
            })
        })
    }
    pub fn layouts(&self) -> &'a LayoutBook {
        self.store.book()
    }
    pub fn pane_layout(&self, tab: u64, side: PaneSide) -> LayoutId {
        indicator_layout::strip_layout(&Tabs(self.tabs), self.store, (tab, side))
    }
    /// The strips of the active tab's drawn panes, from each one's side, id and
    /// where its strip opens.
    pub fn strips(
        &self,
        drawn: impl Iterator<Item = (PaneSide, u64, PixelRect)>,
    ) -> SmallVec<[PaneStrip; MAX_CANVAS_PANES]> {
        let tab = self.tabs.active_id();
        drawn
            .map(|(side, pane, rect)| PaneStrip {
                at: (tab, side),
                pane,
                rect,
                active: self.pane_layout(tab, side),
            })
            .collect()
    }
    fn focused(&self) -> PaneAt {
        let tab = &self.tabs[self.tabs.active_index()];
        (self.tabs.active_id(), tab.focused_side())
    }
    pub fn focused_pane_layout(&self) -> LayoutId {
        indicator_layout::strip_layout(&Tabs(self.tabs), self.store, self.focused())
    }
    /// See `indicator_layout::shown_count`, on the focused pane.
    pub fn shown_count(&self, id: LayoutId) -> usize {
        indicator_layout::shown_count(&Tabs(self.tabs), self.store, self.focused(), id)
    }
    /// Whether tab `tab`'s market prints the forming bar's progress on its
    /// last-price tag.
    pub fn bar_progress_on(&self, tab: u64) -> bool {
        let shown = self.tabs.by_id(tab).map(market_of);
        self.store.market().bar_progress_for(shown)
    }
}

/// The tabs, shared or exclusive, as the indicator layout sync and the
/// registry's deferred view state reach them.
pub struct Tabs<H>(pub H);

impl<S: TabShell + 'static, H: Deref<Target = Arrangement<Tab<S>>>> PaneReads for Tabs<H> {
    fn workspace(&self) -> WorkspaceId {
        self.0.owner()
    }
    fn addresses(&self) -> Vec<PaneAt> {
        self.0.addresses().collect()
    }
    fn pane(&self, at: PaneAt) -> Option<PaneRead<'_>> {
        let pane = self.0.pane_at(at)?.core();
        Some(PaneRead {
            id: pane.id,
            shows: pane.layout.view.layout(),
            named: pane.layout_id(),
            views: &pane.indicators,
        })
    }
}

impl<S: TabShell + 'static, H: DerefMut<Target = Arrangement<Tab<S>>>> IndicatorPanes for Tabs<H> {
    type Pane = PaneCore<S::Threads, S::Flow>;
    fn host(&mut self, at: PaneAt) -> Option<&mut Self::Pane> {
        self.0.pane_at_mut(at).map(StackPane::core_mut)
    }
    fn views_mut(&mut self, at: PaneAt) -> Option<&mut IndicatorViews> {
        self.host(at).map(|pane| &mut pane.indicators)
    }
    fn send(&mut self, at: PaneAt, command: IndicatorCommand) {
        if let Some(pane) = self.host(at) {
            pane.indicator_worker.send(command);
        }
    }
}

/// A view the registry's queued hides and styles land on: refused for
/// another workspace's slot, or a pane the address no longer holds.
impl<S: TabShell + 'static, H: DerefMut<Target = Arrangement<Tab<S>>>> IndicatorViewHost
    for Tabs<H>
{
    fn view_mut(&mut self, target: TabSlot) -> Option<&mut IndicatorView> {
        if target.workspace != self.0.owner() {
            return None;
        }
        let pane = self.host((target.tab, target.side))?;
        (pane.id == target.pane).then_some(())?;
        pane.indicators.view_mut(target.slot)
    }
}

impl<T: WorkerThreads, F: PaneFlow> ScriptLibraryHost for PaneCore<T, F> {
    fn show_unloaded(&mut self, name: &str, title: String, message: String) -> SlotId {
        self.indicators.show_unloaded_script(name, title, message)
    }
}

#[cfg(test)]
#[path = "tab_layout_tests.rs"]
mod tab_layout_tests;
