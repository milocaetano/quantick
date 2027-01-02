//! One open market, owned wholesale.
//!
//! A tab owns its feed connection
//! and channels, its panes and their drawings and indicator slots,
//! its replay link, its notices and its loading state. Nothing market-scoped
//! lives outside one. What stays in the window around it is chrome that is
//! single-instance by nature — one menu bar, one toolbox, one dock, one
//! appearance, one status line — plus the indicator *persistence* layer, which
//! describes a workspace rather than a market.
//!
//! Tabs multiply markets; the split inside a tab ([`crate::pane_stack`])
//! multiplies views of one. The two are orthogonal, and a tab carries its own
//! layout.
//!
//! Contract: [`Tab`] makes every decision and holds no thread, channel,
//! clock or paint; it is generic over the [`TabShell`] that does. Owner:
//! `quantick_session`; the window instantiates it once over its shell.

use crate::feed_state::FeedState;
use crate::pane_stack::TabPane;
use crate::tab_core::Now;
use crate::tab_core::TabCore;
use crate::tab_shell::{OpenedFeed, TabShell};
use quantick_chart::loading::{LoadingTask, LoadingTracker};
use quantick_chart::state::BarConfiguration;
use quantick_chart_interaction::pane::PaneSide;
use quantick_drawings::DrawingId;
use quantick_sources::link_port::LinkPort as _;
use quantick_stores::config::{AppConfig, FeedCapabilities};
use std::borrow::BorrowMut;
use std::path::PathBuf;

pub mod alerts;
mod bar_books;
pub mod context_resize;
mod feed;
pub mod layout;
mod panes;
mod source_owners;
#[cfg(any(test, feature = "test-support"))]
pub mod test_support;

/// Bound depth work per frame so a burst cannot starve the window's input
/// and rendering. The live envelope owns the figure, because the book queue
/// is sized from it.
const BOOK_DRAIN_BUDGET: usize = quantick_backpressure::envelope::BURST_DEPTH_UPDATES_PER_FRAME;

/// Which of a restored tab's panes open with their indicator legend folded.
///
/// A named pair rather than two positional bools: `restore_canvas(.., true,
/// false)` at the call site says nothing about which chart is which, and the
/// two panes are exactly the thing a reader would have to guess.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct LegendFold {
    /// The flow pane's legend.
    pub flow: bool,
    /// The time pane's legend, when the tab has one.
    pub time: bool,
}

/// The collapsed columns and context bands restored with a saved canvas.
pub struct CanvasCollapseRestore<'a> {
    pub context: bool,
    pub flow: bool,
    pub heights: &'a [f32],
    pub collapsed_slots: &'a [bool],
}

/// One open market. See the module docs for what does and does not live here.
pub struct Tab<S: TabShell> {
    /// The market state: selection, records and the decisions a switch makes.
    /// A named field, never `Deref`, so `tab.core.session` and the panes
    /// borrow apart.
    pub core: TabCore<DrawingId>,

    /// The running feed session's state: notices, transport state, told
    /// readings and the newest live trade.
    pub link: FeedState,
    /// The running feed session's channels. Replaced wholesale on every attach.
    pub port: S::Port,
    // Every wait currently in flight in this tab, drawn by one overlay (see
    // crate::loading) while the tab is on screen.
    pub loading: LoadingTracker,

    /// Paper trading for this market: the deterministic simulator plus its
    /// journal, chart layer, dock tab and report.
    ///
    /// Per tab, because a simulated position belongs to a tape. Two tabs on
    /// two markets hold two independent positions, and a position can never
    /// be marked against prints it was not opened against — the invariant
    /// [`TabPaper::on_timeline_reset`](crate::paper::TabPaper::on_timeline_reset) protects when one tab switches
    /// symbol is the same one tab-scoping protects between tabs.
    pub paper: S::Desk,

    /// quantick's own chart, and the only one in the default layout.
    pub flow_pane: S::Pane,
    /// The context charts beside it, top to bottom in the left column.
    ///
    /// Built the first time a layout that shows one is picked, and kept for as
    /// long as the tab lives — switching to a layout that hides them only
    /// stops them being drawn, and must not throw away their indicators and
    /// drawings.
    ///
    /// While one exists it is fed every trade the flow pane is fed, on screen
    /// or not, which is what keeps them in step. The cost is the market's
    /// trades retained once per pane: one tape, N `ChartState`s, and still
    /// only one bar-building path. `MAX_CONTEXT_PANES` is what bounds that
    /// cost. On the heap, never inline: 8 inline panes overflowed the stack.
    pub time_panes: Vec<S::Pane>,
    /// Which panes the canvas shows, how they are sized and folded, and what
    /// the context panes not built yet open with.
    pub canvas: layout::TabCanvas,
    /// What paint and input keep of the canvas between frames.
    pub ui: S::Ui,
    /// The pane the chrome speaks for while this tab is active: status bar,
    /// indicator targeting and the keyboard's drawing grammar (§11).
    /// Meaningless while the canvas is Single — read it through
    /// [`Self::focused_side`], never directly.
    pub focus: PaneSide,
}

impl<S: TabShell> Tab<S> {
    /// A tab on `feed_id`/`symbol`, already streaming through `feed`, showing
    /// bar `spec`.
    ///
    /// `id` and `flow_pane_id` must be unique among the open tabs: pane ids
    /// namespace the window's interaction state, so two tabs sharing them would share
    /// a drag. Context panes take their ids from the window's allocator as
    /// they are built, rather than a tab reserving one it may never use.
    #[must_use]
    pub fn new(
        flow_pane_id: u64,
        feed_id: String,
        symbol: String,
        spec: impl Into<BarConfiguration>,
        feed: S::Handle,
        trades_dir: PathBuf,
        now: Now,
    ) -> Self {
        let mut loading = LoadingTracker::new();
        // The feed starts backfilling the moment it is spawned, so the tab
        // opens with that one load already in flight.
        loading.begin(LoadingTask::History);
        let OpenedFeed {
            port,
            recording,
            reading,
        } = S::open(feed);
        let mut paper = S::desk(trades_dir);
        paper.account_mut().borrow_mut().set_feed(&feed_id);
        Self {
            link: FeedState::new(recording, reading, S::hooks(), now.wall_ms),
            port,
            loading,
            paper,
            flow_pane: S::Pane::flow(flow_pane_id, spec, symbol.clone()),
            core: TabCore::new(feed_id, symbol, now),
            time_panes: Vec::new(),
            canvas: layout::TabCanvas::default(),
            ui: S::Ui::default(),
            focus: PaneSide::Flow,
        }
    }

    /// Everything this tab must settle before it is dropped.
    ///
    /// Feeds and workers need nothing: their loops end when the channels go
    /// with the tab. The simulator does — an open position is state the user
    /// created, and the honesty contract says it ends in an explicit, labeled,
    /// journaled flatten, never by silently vanishing with its window.
    pub fn close(&mut self) {
        self.paper.on_timeline_reset();
    }

    /// Take over a freshly spawned feed: channels, capabilities, commands and
    /// replay link in one move.
    ///
    /// The old handle goes with the old feed thread, which stops when its
    /// receivers drop. The old feed's trouble is not the new feed's, so the
    /// notice and the transport state start clean — switching away from a
    /// blocked source must not leave its instruction on screen.
    ///
    /// `keep_timeline` (a reconnect to the *same* market) decides only what is
    /// *forgotten*: it keeps every record built from the old session —
    /// candles, history prefixes, how far back the tab reached — because a
    /// socket that dropped and came back is still the same instrument.
    /// Everything tied to the handle itself is replaced either way, because an
    /// in-flight reply belongs to a channel that is about to be dropped.
    fn attach_with(&mut self, handle: S::Handle, keep_timeline: bool) {
        // The old market's candles, and how far back it reached, describe the
        // old market; anything in flight belongs to the channel about to be
        // dropped, and the run to the old session's tape. New capabilities first.
        let OpenedFeed {
            port,
            recording,
            reading,
        } = S::open(handle);
        self.link.feed_capabilities = reading.capabilities;
        self.run_session(None, crate::Act::Attach { keep_timeline });
        if !keep_timeline {
            // A seam and a resume floor both belong to the timeline being
            // thrown away with them. Left standing across a market switch, the
            // floor filters the *new* market's prints against the old one's
            // clock and writes a fabricated gap on a chart that never
            // reconnected.
            self.link.forget_timeline();
        } else {
            // A kept timeline needs no refill, so nothing restarts the history
            // wait — but a request the old session never answered would spin
            // its spinner for the rest of the session. Every outstanding one
            // belonged to the channel about to be dropped.
            self.loading.set_active(LoadingTask::History, false);
            self.link.feed_integrity.feed_replaced();
        }
        let mut previous = std::mem::replace(&mut self.port, port);
        let live = quantick_paper::report::SessionSource::Live;
        // The journal still names the source being replaced, and `active` its
        // market: a recording's prices are never the live market's.
        let same_market = recording.is_none()
            && self.paper.account_mut().borrow_mut().session_source() == live
            && self.core.active.0 == self.core.feed_id
            && self.core.active.1 == self.core.symbol;
        if same_market {
            self.port.succeed(&mut previous);
        }
        // The old feed thread stops here.
        drop(previous);
        let (said, seen) = (self.link.quote.decimals, self.link.quote.tape_decimals);
        self.link.attach(recording, reading, self.core.now.wall_ms);
        if same_market {
            // The prints come back before the venue repeats itself.
            self.link.quote.decimals = said;
            self.link.quote.tape_decimals = seen;
        }
        // The journal records where a session's trades came from; the
        // attached handle is the single truth for that.
        self.paper
            .account_mut()
            .borrow_mut()
            .set_feed(&self.core.feed_id);
        self.paper
            .account_mut()
            .borrow_mut()
            .set_session_source(if self.link.replay.is_some() {
                quantick_paper::report::SessionSource::Replay
            } else {
                quantick_paper::report::SessionSource::Live
            });
        let recorded = self
            .link
            .replay
            .as_ref()
            .map(|replay| replay.recorded_day());
        (self.paper.account_mut().borrow_mut()).set_recorded_day(recorded);
    }

    /// Tell the feed state what the running feed says now: once a tick, as
    /// its drain begins.
    pub fn tell_feed(&mut self) {
        self.link.tell(S::reading(&self.port));
        let Some(replay) = self.link.replay.as_mut() else {
            return;
        };
        // Summed only after the last print, and again when a close lands later.
        if !replay.status.finished {
            replay.result = None;
            return;
        }
        let account = self.paper.account_mut().borrow_mut();
        let closes = Some(account.simulator_trades().len());
        if replay.result.as_ref().map(|r| r.closes) != closes {
            let day = replay.session.day_start_ms()..=replay.status.end_ms;
            replay.result = Some(account.day_result(day));
        }
        if let Some(result) = &mut replay.result {
            result.open = !account.is_flat();
        }
    }

    /// Drop the transient pointer state of every pane's overlay, for a change
    /// that re-cuts the bars under it — a spec switch, a source reset.
    ///
    /// The *objects* survive: their anchors carry market time, so they are
    /// re-expressed against the new series rather than discarded (`ChartPane::
    /// reanchor_drawings`). A drawing belongs to the trader who placed it and
    /// leaves when they delete it, not when the chart is re-cut underneath.
    ///
    /// What cannot survive is a gesture in flight: a half-finished drag is
    /// holding pixel coordinates of bars that no longer exist there.
    fn drop_overlay_gestures(&mut self) {
        for pane in self.panes_mut() {
            pane.gestures.hover = None;
            pane.gestures.press_position = None;
            pane.gestures.press_started_empty = false;
            pane.gestures.cancel_drag();
        }
    }

    /// What the selected feed's backend can do.
    ///
    /// A feed missing from the config can do nothing — the selection is snapped
    /// back on the next switch, and until then no affordance may promise data
    /// nothing is streaming.
    pub fn capabilities(&self, config: &AppConfig) -> FeedCapabilities {
        // A feed missing from the config resolves to no provider, so nothing is
        // streaming and nothing may be promised.
        if config.provider_of(&self.core.feed_id).is_none() && self.link.replay.is_none() {
            return FeedCapabilities::none();
        }
        // Otherwise the running feed answers for itself. Each source declares
        // what it is — a recording has trades and no depth, a bridge session
        // knows whether its symbol has a book or a tape — and every affordance
        // already asks the capability rather than the provider name, so they
        // enable and disable themselves from this one value.
        self.link.feed_capabilities
    }
}

/// The tab as the workspace arrangement holds it.
impl<S: TabShell> quantick_workspace::arrangement::TabRuntime for Tab<S> {
    fn feed(&self) -> &str {
        &self.core.feed_id
    }
    fn symbol(&self) -> &str {
        &self.core.symbol
    }
    fn close(&mut self) {
        Tab::close(self);
    }
}

#[cfg(any(test, feature = "test-support"))]
impl<S: TabShell> Tab<S> {
    /// Swap in a feed the test drives, through the same path a respawn takes.
    pub fn attach_for_test(&mut self, handle: S::Handle) {
        self.attach_with(handle, false);
    }
}

#[cfg(test)]
#[path = "tab_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "tab_rebuild_tests.rs"]
mod rebuild_tests;

#[cfg(test)]
#[path = "tab_feed_reading_tests.rs"]
mod feed_reading_tests;

#[cfg(test)]
#[path = "tab_armed_region_tests.rs"]
mod armed_region_tests;

#[cfg(test)]
#[path = "tab_asset_look_tests.rs"]
mod asset_look_tests;

#[cfg(test)]
#[path = "tab_layer_reads_tests.rs"]
mod layer_reads_tests;

#[cfg(test)]
#[path = "tab_undo_side_tests.rs"]
mod undo_side_tests;

#[cfg(test)]
#[path = "tab_source_reset_tests.rs"]
mod source_reset_tests;

#[cfg(test)]
#[path = "tab_plugin_retry_tests.rs"]
mod plugin_retry_tests;

#[cfg(test)]
#[path = "tab_source_drain_tests.rs"]
mod source_drain_tests;

#[cfg(test)]
#[path = "tab_tape_scope_tests.rs"]
mod tape_scope_tests;
