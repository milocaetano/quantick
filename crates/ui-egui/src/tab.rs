//! One open market, owned wholesale.
//!
//! §11 of `docs/ux/ui-design-model.md` draws the line: a tab owns its feed
//! connection and channels, its panes and their drawings and indicator slots,
//! its replay link, its notices and its loading state. Nothing market-scoped
//! lives outside one. What stays in the window around it is chrome that is
//! single-instance by nature — one menu bar, one toolbox, one dock, one
//! appearance, one status line — plus the indicator *persistence* layer, which
//! describes a workspace rather than a market.
//!
//! Tabs multiply markets; the split inside a tab ([`crate::pane`]) multiplies
//! views of one. The two are orthogonal, and a tab carries its own layout.

/// Only the tests below allocate pane ids directly; the panes a layout
/// change adds now take theirs in [`layout`].
#[cfg(test)]
use crate::canvas_layout::PaneIdAllocator;
use crate::config::{AppConfig, FeedCapabilities};
use crate::loading::{LoadingTask, LoadingTracker};
use crate::pane::{ChartPane, PaneIndex, PaneSide};
use crate::paper_trading::PaperTrading;
use crate::state::BarConfiguration;
use crate::tab_link::{self, FeedHandle, FeedPort};
use quantick_session::feed_state::FeedState;
pub use quantick_session::tab_core::Now;
use std::path::PathBuf;

pub(crate) mod alerts;
pub(crate) mod canvas;
pub(crate) mod context_resize;
mod feed;
pub(crate) mod layout;
mod market_tab;
mod panes;
mod source_owners;
mod strategies;

pub use canvas::CanvasChrome;
pub(crate) use canvas::{paint_rail, rail_hot};
#[cfg(test)]
pub use quantick_session::HISTORY_NOTE_LINGER;
pub use quantick_session::HistoryPolicy;
#[cfg(test)]
pub use quantick_session::OlderCandles;

/// Bound depth work per frame so a burst cannot starve egui input/rendering.
/// The live envelope owns the figure, because the book queue is sized from it.
const BOOK_DRAIN_BUDGET: usize = crate::live_envelope::BURST_DEPTH_UPDATES_PER_FRAME;
/// Thickness of the accent frame marking the focused pane. Drawn only while
/// two or more panes are on screen: a lone pane is focused by definition. The
/// trader asked for it over the old 1 px header rule, which read as nothing
/// and left no way to tell which chart a click had activated.
pub(crate) const FOCUS_FRAME_PX: f32 = 2.0;

pub use crate::canvas_layout::CanvasLayout;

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
pub(crate) struct CanvasCollapseRestore<'a> {
    pub context: bool,
    pub flow: bool,
    pub heights: &'a [f32],
    pub collapsed_slots: &'a [bool],
}

/// One open market. See the module docs for what does and does not live here.
pub struct Tab {
    /// The market state: selection, records and the decisions a switch makes.
    /// A named field, never `Deref`, so `tab.core.session` and the panes
    /// borrow apart.
    pub core: crate::strategy_anchors::TabCore,

    /// The running feed session's state: notices, transport state, told
    /// readings and the newest live trade.
    pub link: FeedState,
    /// The running feed session's channels. Replaced wholesale on every attach.
    pub port: FeedPort,
    // Every wait currently in flight in this tab, drawn by one overlay (see
    // crate::loading) while the tab is on screen.
    pub loading: LoadingTracker,

    /// Which pane the order-entry gesture belonged to last frame.
    ///
    /// Only consulted while a paper drag is in progress: the pointer may
    /// wander out of the pane that owns the grabbed line — or into another
    /// one — and the price under the drag must keep being read against the
    /// scale the gesture started on. Between gestures the pointer decides
    /// afresh every frame, so this never pins anything.
    paper_drag_pane: Option<PaneIndex>,

    /// Paper trading for this market: the deterministic simulator plus its
    /// journal, chart layer, dock tab and report.
    ///
    /// Per tab, because a simulated position belongs to a tape. Two tabs on
    /// two markets hold two independent positions, and a position can never
    /// be marked against prints it was not opened against — the invariant
    /// [`PaperTrading::on_timeline_reset`] protects when one tab switches
    /// symbol is the same one tab-scoping protects between tabs.
    pub paper: PaperTrading,

    /// quantick's own chart, and the only one in the default layout.
    pub flow_pane: ChartPane,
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
    pub time_panes: Vec<ChartPane>,
    /// Which panes the canvas shows, how they are sized and folded, and what
    /// the context panes not built yet open with.
    pub canvas: layout::TabCanvas,
    /// The pane the chrome speaks for while this tab is active: status bar,
    /// indicator targeting and the keyboard's drawing grammar (§11).
    /// Meaningless while the canvas is Single — read it through
    /// [`Self::focused_side`], never directly.
    pub focus: PaneSide,
}

impl Tab {
    /// A tab on `feed_id`/`symbol`, already streaming through `feed`, showing
    /// bar `spec`.
    ///
    /// `id` and `flow_pane_id` must be unique among the open tabs: pane ids
    /// namespace egui interaction state, so two tabs sharing them would share
    /// a drag. Context panes take their ids from the window's allocator as
    /// they are built, rather than a tab reserving one it may never use.
    #[must_use]
    pub fn new(
        flow_pane_id: u64,
        feed_id: String,
        symbol: String,
        spec: impl Into<BarConfiguration>,
        feed: FeedHandle,
        trades_dir: PathBuf,
        now: Now,
    ) -> Self {
        let mut loading = LoadingTracker::new();
        // The feed starts backfilling the moment it is spawned, so the tab
        // opens with that one load already in flight.
        loading.begin(LoadingTask::History);
        let (port, recording) = FeedPort::open(feed);
        let reading = tab_link::reading(&port);
        Self {
            link: FeedState::new(recording, reading, tab_link::hooks(), now.wall_ms),
            port,
            loading,
            paper: PaperTrading::with_trades_dir(trades_dir),
            paper_drag_pane: None,
            flow_pane: ChartPane::flow(flow_pane_id, spec, symbol.clone()),
            core: crate::strategy_anchors::TabCore::new(feed_id, symbol, now),
            time_panes: Vec::new(),
            canvas: layout::TabCanvas::default(),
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
    fn attach_with(&mut self, handle: FeedHandle, keep_timeline: bool) {
        // The old market's candles, and how far back it reached, describe the
        // old market; anything in flight belongs to the channel about to be
        // dropped, and the run to the old session's tape. New capabilities first.
        let (port, recording) = FeedPort::open(handle);
        let reading = tab_link::reading(&port);
        self.link.feed_capabilities = reading.capabilities;
        self.run_session(None, quantick_session::Act::Attach { keep_timeline });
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
        self.port = port;
        self.link.attach(recording, reading, self.core.now.wall_ms);
        // The journal records where a session's trades came from; the
        // attached handle is the single truth for that.
        self.paper.account_mut().set_feed(&self.core.feed_id);
        self.paper
            .account_mut()
            .set_session_source(if self.link.replay.is_some() {
                quantick_paper::report::SessionSource::Replay
            } else {
                quantick_paper::report::SessionSource::Live
            });
    }

    /// Tell the feed state what the running feed says now: once a tick, as
    /// its drain begins.
    pub fn tell_feed(&mut self) {
        self.link.tell(tab_link::reading(&self.port));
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

#[cfg(test)]
impl Tab {
    /// Forget which candle generation was acted on, so the next poll treats
    /// the feed's as new — what a reconnect storing a fresh block does.
    pub fn forget_ohlcv_generation_for_test(&mut self) {
        self.core.session.forget_candle_generations();
    }

    /// Swap in a feed the test drives, through the same path a respawn takes.
    pub fn attach_for_test(&mut self, handle: FeedHandle) {
        self.attach_with(handle, false);
    }

    /// The command channel this tab's feed port sends on.
    pub fn port_commands(&self) -> &tokio::sync::mpsc::Sender<quantick_feed::FeedCommand> {
        quantick_feed::port::test_support::commands(&self.port)
    }

    /// The replay playhead this tab's feed port reads, while it plays one.
    pub fn port_replay_status(
        &self,
    ) -> Option<&std::sync::Arc<quantick_feed::replay::ReplayStatus>> {
        quantick_feed::port::test_support::replay_status(&self.port)
    }

    /// Make `recording`, with no worker behind it, this tab's source without
    /// an attach: the state plays its session, the port its playhead.
    pub fn play_detached_for_test(&mut self, recording: quantick_feed::ReplayLink) {
        quantick_feed::replay::test_support::play_on(&mut self.port, &recording);
        self.link.replay = Some(quantick_session::feed_state::ReplayView {
            session: recording.session,
            status: recording.status.reading(),
        });
    }
}

#[cfg(test)]
mod tests;
