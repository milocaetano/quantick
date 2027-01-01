//! The workspace's alert host: the alert owner ([`AlertRuntime`]) with the
//! clocks it reads and the observer cache the tabs' drains feed, the frame's
//! delivery of the tabs' alarms, the chart context an alert is written for,
//! and the window's side of an alert request over the layout adapter.
//!
//! What a delivery shows (the toast and the popup) is the window's: it gets
//! the notices back. What a request reveals (the dock) is the window's too,
//! lent to [`RequestAdapter`] as a closure.

use std::time::Instant;

use quantick_alerts::delivery::AlertState;
use quantick_alerts::{DurableDrawingRef, MarketRef, ResetReason};
use quantick_control_wire::alerts::{DrawingSelector, TargetResolveError};
use quantick_drawings::DrawingId;
use quantick_session::pane_alerts::{Facts, Observer};
use quantick_session::tab::Tab;
use quantick_session::tab_core::TabCore;
use quantick_session::tab_shell::TabShell;
use quantick_stores::alerts::{
    AlertRuntime, Cache, FrameDelivery, HeldKind, HeldNotice, Notice, Observation, Source,
};
use quantick_ui_model::alerts::requests::{self, DrawingCopy, RequestHost, ShownPane};
use quantick_ui_model::alerts::{Context, DrawingChoice};
use quantick_ui_model::layout_ops::LayoutPanes as _;
use quantick_workspace::arrangement::Arrangement;

use crate::layout_adapter::{LayoutAdapter, LayoutChrome};
use crate::metrics::{instant_now, wall_clock_ms};

/// The alert owner, the monotonic origin its idle expiry counts from, and the
/// observer cache that bounds the source census to one frame.
pub struct Runtime {
    pub core: AlertRuntime,
    pub clock_origin: Instant,
    pub cache: Cache,
}

impl Runtime {
    /// Open the alerts stored at `path`, as of `utc_ms`.
    #[must_use]
    pub fn new(path: std::path::PathBuf, utc_ms: i64) -> Self {
        Self {
            core: AlertRuntime::open(path, utc_ms),
            clock_origin: instant_now(),
            cache: Cache::default(),
        }
    }

    /// Bound the source census so closed tabs cannot remain active forever.
    pub fn begin_frame(&mut self) {
        self.cache.begin();
    }

    /// Reserved source-absence and idle-expiry tick, even when no prints arrive.
    pub fn end_frame(&mut self) {
        let mono_ms = self.mono_ms();
        self.cache.end(&mut self.core, wall_clock_ms(), mono_ms);
    }

    fn mono_ms(&self) -> u64 {
        self.clock_origin.elapsed().as_millis() as u64
    }

    /// Frame delivery docking: the tabs' script alarms (what the armed
    /// scripts rang) and strategy alarms go to the alert owner, which decides
    /// what sounds and shows. A trading lock's close that did not go through
    /// and the positions no lock watches join them. The notices are the window's to show; the script alarms
    /// delivered this frame are answered for the journal.
    pub fn deliver<S: TabShell>(
        &mut self,
        tabs: &mut Arrangement<Tab<S>>,
        audio: &mut AlertState,
    ) -> FrameDelivery {
        let raised: Vec<_> = (tabs.iter_mut())
            .flat_map(|tab| {
                let TabCore {
                    market,
                    alarm_labels,
                    ..
                } = &mut tab.core;
                (market.drain_rings()).filter_map(|alarm| alarm_labels.raise(alarm))
            })
            .collect();
        let strategy_cues: Vec<_> = (tabs.iter_mut())
            .flat_map(|tab| tab.core.market.drain_alarms())
            .collect();
        let mono_ms = self.mono_ms();
        let mut frame =
            (self.core).deliver_frame(audio, raised, strategy_cues, wall_clock_ms(), mono_ms);
        let unclosed = (tabs.iter_mut()).filter_map(|tab| tab.paper.take_lock_close());
        frame.notices.extend(unclosed.map(|close| {
            Notice::Held(HeldNotice {
                title: close.title,
                message: close.message,
                kind: HeldKind::LockClose {
                    update: close.update,
                },
            })
        }));
        let unwatched = (tabs.iter_mut()).filter_map(|tab| tab.paper.take_unwatched());
        frame.notices.extend(unwatched.map(|left| {
            Notice::Held(HeldNotice {
                title: left.title,
                message: left.message,
                kind: HeldKind::Unwatched {
                    positions: left.positions,
                },
            })
        }));
        frame
    }
}

impl Observer for Runtime {
    fn reset(&mut self, reason: ResetReason) {
        self.cache.reset(&mut self.core, reason);
    }
    fn source(&mut self, source: Source<'_>) {
        self.cache.source(source);
    }
    fn pane(&mut self, facts: Facts<'_>, observation: Option<Observation<'_>>) {
        let mono_ms = self.mono_ms();
        (self.cache).pane(&mut self.core, facts, observation, wall_clock_ms, mono_ms);
    }
}

/// The chart `pane` of tab `tab_id` as an alert is written for it: its
/// market, last price, the wall clock and the drawings it can target.
#[must_use]
pub fn context<S: TabShell>(
    tab: &Tab<S>,
    pane: &S::Pane,
    tab_id: u64,
    display_offset_minutes: i32,
) -> Context {
    let source = TabCore::<DrawingId>::alert_source(&tab.core.active, tab.link.replay_path());
    Context {
        market: MarketRef {
            source: source.to_context(),
            symbol: tab.core.active.1.clone(),
            aggregation: pane.series.bar_config(),
        },
        price: quantick_chart::market_fold::last_price(&pane.series.state),
        utc_ms: wall_clock_ms(),
        display_offset_minutes,
        drawings: DrawingChoice::of_drawings(&pane.drawings, tab_id, pane.id),
    }
}

/// The window's side of an alert request: the layout ports a target resolves
/// through, and the dock the manager opens beside.
pub struct RequestAdapter<'a, S, C, D>
where
    S: TabShell + 'static,
    C: LayoutChrome<S>,
    D: FnMut(),
{
    pub layout: LayoutAdapter<'a, S, C>,
    /// Show the dock, collapsed, so the manager has its edge.
    pub reveal_dock: D,
}

impl<S, C, D> RequestHost for RequestAdapter<'_, S, C, D>
where
    S: TabShell + 'static,
    C: LayoutChrome<S>,
    D: FnMut(),
{
    fn alert_resolve_target(
        &mut self,
        selector: DrawingSelector,
    ) -> Result<DurableDrawingRef, TargetResolveError> {
        self.layout.resolve_alert_target(selector)
    }
    fn reveal_dock(&mut self) {
        (self.reveal_dock)();
    }
    fn shown_panes(&self) -> Vec<ShownPane> {
        let tabs = &*self.layout.tabs;
        let active = tabs.active_id();
        let mut panes = Vec::new();
        for (tab_index, (tab_id, tab)) in tabs.iter_with_ids().enumerate() {
            let focused = (tab_id == active).then(|| tab.focused_pane().id);
            panes.extend(tab.panes().map(|(pane, _)| ShownPane {
                tab_index,
                pane_id: pane.id,
                key: pane.layout.drawings_key.clone(),
                focused: focused == Some(pane.id),
                drawings: requests::ShownDrawing::of_shown(&pane.drawings),
            }));
        }
        panes
    }
    fn select_copy(&mut self, copy: DrawingCopy) {
        let tabs = &mut *self.layout.tabs;
        tabs.select(copy.tab_index);
        if let Some(tab) = tabs.get_mut(copy.tab_index) {
            tab.aim_drawing_at(copy.pane_id);
            if let Some(pane) = tab.panes_mut().find(|pane| pane.id == copy.pane_id) {
                pane.drawings.select(Some(copy.index));
            }
        }
    }
    fn note(&mut self, message: String) {
        self.layout.chrome.note(message, instant_now());
    }
    fn held_drawings(&mut self) -> Vec<DurableDrawingRef> {
        self.layout.persist_changed_drawings(instant_now());
        (self.layout.tabs.iter_with_ids())
            .flat_map(|(_, tab)| tab.panes())
            .flat_map(|(pane, _)| pane.drawings.items())
            .filter_map(|drawing| drawing.durable_identity.clone())
            .collect()
    }
}

/// The alert targets explicit drawing deletes removed since the last call, on
/// every pane of every tab.
pub fn take_deleted_targets<S: TabShell>(tabs: &mut Arrangement<Tab<S>>) -> Vec<DurableDrawingRef> {
    (tabs.iter_with_ids_mut())
        .flat_map(|(_, tab)| tab.panes_mut())
        .flat_map(|pane| pane.drawings.take_deleted_targets())
        .collect()
}

#[cfg(test)]
#[path = "alerts_host_tests.rs"]
mod alerts_host_tests;
