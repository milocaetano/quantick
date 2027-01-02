//! A tab on a test shell: a feed port the test queues events on and sets
//! readings on, a pane and its order flow on the test host's threads, and a
//! paper desk journaling under a scratch directory. Other crates' tests reach
//! the shell through the `test-support` feature; the ready-made tabs, which
//! need this crate's scratch directory, stay in its own tests.

use std::collections::VecDeque;
use std::convert::Infallible;
use std::ops::{Deref, DerefMut};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
#[cfg(test)]
use std::sync::atomic::{AtomicU32, Ordering};

use quantick_backpressure::envelope::INDICATOR_EVENT_QUEUE;
use quantick_backpressure::worker::test_threads::{TestThreads, monotonic};
use quantick_chart::geometry::PixelRect;
use quantick_chart::indicator_session::IndicatorWorker;
use quantick_chart::state::BarConfiguration;
use quantick_chart::style::ChartStyle;
use quantick_engine::Trade;
#[cfg(test)]
use quantick_engine::bar_registry::definitions::TICK;
use quantick_engine::bar_registry::definitions::TIME;
use quantick_layers::ChartLayer;
use quantick_orderbook::DepthEvent;
use quantick_orderflow::{ConfigDoor, HeatmapConfig};
use quantick_paper::account::PaperAccount;
use quantick_replay::Session;
use quantick_replay::clock::{Playback, PlaybackConfig, Playhead};
use quantick_sources::config::{FeedCapabilities, MetaTraderSettings};
use quantick_sources::feed_event::{FeedEvent, FeedNotice};
use quantick_sources::link_port::{LinkPort, Pull};
use quantick_sources::link_request::{Delivery, LinkRequest};
use quantick_sources::timing::FeedLatency;
#[cfg(test)]
use quantick_stores::bubble_asset_store::AssetBubblesStore;
use quantick_stores::config::{AppConfig, FeedConfig};
use quantick_stores::plugins::PluginRegistry;
use rust_decimal::Decimal;
use std::collections::BTreeMap;

use super::Tab;
use crate::feed_state::{FeedHooks, FeedReading, ReplayView};
use crate::pane_core::{Drawings, PaneCore, PaneFlow};
use crate::pane_flow::OrderflowPane;
use crate::pane_live_trade::PrintPaper;
use crate::pane_stack::{DrawnChart, StackPane, TabPane};
use crate::paper::TabPaper;
use crate::tab_core::source::RecordingNote;
use crate::tab_shell::{OpenedFeed, TabDesk, TabShell};

/// A feed the test speaks through: queued events and notices, whether the
/// event or depth channel is closed behind them, and what the feed reads out. A
/// reading left unset is a Binance feed with no latency split and no
/// recording; one set is what opening the port plays.
#[derive(Default)]
pub struct FakePort {
    pub events: VecDeque<FeedEvent>,
    pub events_closed: bool,
    /// Whether the depth channel is closed: the book drain reads Closed.
    pub depth_closed: bool,
    pub notices: VecDeque<FeedNotice>,
    pub capabilities: Option<FeedCapabilities>,
    pub latency: Option<FeedLatency>,
    pub playback: Option<Playback>,
    pub recording: Option<std::sync::Arc<Session>>,
    /// Every request the tab sent, oldest first.
    pub requests: Vec<LinkRequest>,
    /// How many ports in a row this one took over from.
    pub inherited: u32,
}

impl LinkPort for FakePort {
    type Depth = DepthEvent;
    fn next_event(&mut self) -> Pull<FeedEvent> {
        match self.events.pop_front() {
            Some(event) => Pull::Item(event),
            None if self.events_closed => Pull::Closed,
            None => Pull::Empty,
        }
    }
    fn next_depth(&mut self) -> Pull<DepthEvent> {
        if self.depth_closed {
            Pull::Closed
        } else {
            Pull::Empty
        }
    }
    fn book_queue_len(&self) -> usize {
        0
    }
    fn next_notice(&mut self) -> Option<FeedNotice> {
        self.notices.pop_front()
    }
    fn request(&mut self, request: LinkRequest) -> Delivery {
        self.requests.push(request);
        Delivery::Sent
    }
    fn succeed(&mut self, previous: &mut Self) {
        self.inherited = previous.inherited + 1;
    }
}

/// The order-flow view a test pane hears its prints through.
pub struct TestFlow(OrderflowPane<TestThreads>);

impl Deref for TestFlow {
    type Target = OrderflowPane<TestThreads>;
    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

impl DerefMut for TestFlow {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.0
    }
}

impl PaneFlow for TestFlow {
    fn record_trade(&mut self, trade: &Trade) {
        self.0.record_trade(trade);
    }
    fn record_history(&mut self, trades: &[Trade]) {
        self.0.record_history(trades);
    }
    fn observe_tape_price_grid(&mut self, step: Decimal, reference_price: Option<Decimal>) {
        self.0.observe_tape_price_grid(step, reference_price);
    }
    fn reset_flow_executions(&mut self) {
        self.0.reset_flow_executions();
    }
    fn worker_progress(&self) -> Option<quantick_backpressure::progress::ProgressSnapshot> {
        Some(self.0.worker_progress())
    }
}

impl ConfigDoor for TestFlow {
    fn config(&self) -> &HeatmapConfig {
        ConfigDoor::config(&self.0)
    }
    fn edit_config(&mut self, edit: &mut dyn FnMut(&mut HeatmapConfig)) -> bool {
        ConfigDoor::edit_config(&mut self.0, edit)
    }
}

/// A pane on the test host's threads, drawn only where a test says it landed.
pub struct TestPane(PaneCore<TestThreads, TestFlow>, Drawn);

/// What a test says the last frame laid out.
#[derive(Default)]
struct Drawn {
    area: Option<PixelRect>,
    chart: Option<DrawnChart>,
    auto_range: Option<(f64, f64)>,
}

impl TestPane {
    /// Where the last frame painted this pane, as the window would publish it.
    pub fn drawn_at(&mut self, area: PixelRect) {
        self.1.area = Some(area);
    }
    /// Where the last frame drew the chart inside the pane.
    pub fn chart_drawn_at(&mut self, chart: DrawnChart) {
        self.1.chart = Some(chart);
    }
    /// The price range the last auto fit chose.
    pub fn fitted(&mut self, low: f64, high: f64) {
        self.1.auto_range = Some((low, high));
    }
}

impl Deref for TestPane {
    type Target = PaneCore<TestThreads, TestFlow>;
    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

impl DerefMut for TestPane {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.0
    }
}

impl StackPane for TestPane {
    type Threads = TestThreads;
    type Flow = TestFlow;
    fn core(&self) -> &PaneCore<TestThreads, TestFlow> {
        &self.0
    }
    fn core_mut(&mut self) -> &mut PaneCore<TestThreads, TestFlow> {
        &mut self.0
    }
}

impl TabPane for TestPane {
    fn flow(id: u64, spec: impl Into<BarConfiguration>, symbol: String) -> Self {
        let flow = TestFlow(crate::pane_flow::test_support::pane_on(&symbol));
        open(id, spec.into(), Some(flow))
    }
    fn time(id: u64, interval_ms: i64) -> Self {
        open(id, TIME.of(interval_ms.max(1)), None)
    }
    fn reset_series(&mut self) {
        self.0.reset_series();
    }
    fn visible_slots(&self) -> Option<(usize, usize)> {
        None
    }
    fn drawn_area(&self) -> Option<PixelRect> {
        self.1.area
    }
    fn drawn_chart(&self) -> Option<DrawnChart> {
        self.1.chart
    }
    fn auto_range(&self) -> Option<(f64, f64)> {
        self.1.auto_range
    }
    fn forget_lane_divider(&mut self) {}
    fn sync_price_axis_mode(&mut self) {}
    fn reset_time_axis(&mut self, _tape: bool) -> bool {
        false
    }
    fn carved_band_refusal(&self, _band: &quantick_drawings::DrawingBand) -> Option<&'static str> {
        None
    }
    fn apply_layer_states(&mut self, states: &BTreeMap<ChartLayer, bool>) {
        quantick_layers::apply_states(&mut self.0.layer_write(), states);
    }
    fn inherit_layer_states(&mut self, _from: &Self, _style: &ChartStyle) {}
}

/// A pane on `spec` with no marks and the default layer catalog.
fn open(id: u64, spec: BarConfiguration, flow: Option<TestFlow>) -> TestPane {
    let worker = IndicatorWorker::start::<TestThreads>(
        monotonic(),
        INDICATOR_EVENT_QUEUE,
        str::to_owned,
        Some(&quantick_indicators::javascript::fake::FAKE_RUNTIME),
    );
    let drawings = Drawings::default();
    TestPane(
        PaneCore::new(id, spec, flow, worker, drawings, Default::default()),
        Drawn::default(),
    )
}

/// The paper desk a test tab trades on.
pub struct TestDesk(TabPaper<PaperAccount>);

impl Deref for TestDesk {
    type Target = TabPaper<PaperAccount>;
    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

impl DerefMut for TestDesk {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.0
    }
}

impl PrintPaper for TestDesk {
    type Account = PaperAccount;
    fn on_print(&mut self, trade: &Trade) {
        self.0.on_trade(trade);
    }
    fn tab_paper(&mut self) -> &mut TabPaper<PaperAccount> {
        &mut self.0
    }
}

impl TabDesk for TestDesk {
    fn set_symbol(&mut self, symbol: &str) {
        self.0.set_symbol(symbol);
    }
}

/// The test shell: every feed it opens is a [`FakePort`] on a Binance-capable
/// feed, and it plays the recording the port holds.
pub enum TestShell {}

impl TabShell for TestShell {
    type Threads = TestThreads;
    type Flow = TestFlow;
    type Pane = TestPane;
    type Port = FakePort;
    type Desk = TestDesk;
    type Ui = ();
    type Handle = FakePort;
    type Recording = Infallible;

    fn open(handle: FakePort) -> OpenedFeed<FakePort> {
        let reading = Self::reading(&handle);
        OpenedFeed {
            recording: handle.recording.clone(),
            port: handle,
            reading,
        }
    }
    fn reading(port: &FakePort) -> FeedReading {
        FeedReading {
            capabilities: port.capabilities.unwrap_or_else(shipped_capabilities),
            latency: port.latency,
            playback: port.playback,
        }
    }
    fn hooks() -> FeedHooks {
        FeedHooks::default()
    }
    fn detach_recording(_port: &mut FakePort) {}
    fn desk(trades_dir: PathBuf) -> TestDesk {
        TestDesk(TabPaper::new(PaperAccount::with_trades_dir(trades_dir)))
    }
    fn describe(recording: &Infallible) -> RecordingNote {
        match *recording {}
    }
    fn spawn_recording(recording: Infallible, _mt: &MetaTraderSettings) -> FakePort {
        match recording {}
    }
    fn reveal(_dir: &Path) {}
    fn shelf() -> Option<PathBuf> {
        None
    }
    fn spawn_live(
        _feed: &FeedConfig,
        _symbol: &str,
        _mt: &MetaTraderSettings,
        _shelf: Option<PathBuf>,
    ) -> FakePort {
        FakePort::default()
    }
}

/// A paper trade at `agg_id`, a tenth of a second apart from its neighbours.
pub fn trade(agg_id: u64) -> Trade {
    Trade {
        agg_id,
        timestamp_ms: 1_000 + agg_id as i64 * 100,
        price: Decimal::from(100) + Decimal::new(agg_id as i64 % 20, 1),
        quantity: Decimal::ONE,
        side: if agg_id.is_multiple_of(2) {
            quantick_engine::Side::Buy
        } else {
            quantick_engine::Side::Sell
        },
    }
}

/// A sink that plays nothing, for a call that only needs somewhere to warm up.
pub struct Silent;

impl quantick_alerts::delivery::AlertSink for Silent {
    fn play(&mut self, _cues: &[quantick_alerts::sound::Cue]) -> Result<(), &'static str> {
        Ok(())
    }
}

/// `config` as a launch with quantick's shipped plugins loads it, keeping its
/// own feeds only.
pub fn with_shipped_plugins(mut config: AppConfig) -> AppConfig {
    static SHIPPED: OnceLock<PluginRegistry> = OnceLock::new();
    let shipped = SHIPPED.get_or_init(|| {
        PluginRegistry::discover(&Path::new(env!("CARGO_MANIFEST_DIR")).join("../../plugins"))
    });
    let own: Vec<String> = config.feeds.iter().map(|feed| feed.id.clone()).collect();
    config.register_installed_plugins(shipped);
    config.feeds.retain(|feed| own.contains(&feed.id));
    config
}

/// What the shipped `binance` feed can do before it says otherwise: trades,
/// book, paging and candles.
pub fn shipped_capabilities() -> FeedCapabilities {
    let config = test_config();
    // Its one feed.
    let feed = &config.feeds[0];
    feed.manifest().starting_capabilities.into()
}

/// A one-feed config on `binance` with symbols `TESTUSDT` and `ETHUSDT`.
pub fn test_config() -> AppConfig {
    with_shipped_plugins(AppConfig::with_feeds(
        "binance",
        "TESTUSDT",
        vec![FeedConfig::new(
            "binance",
            "Binance",
            "binance",
            &["TESTUSDT", "ETHUSDT"],
        )],
    ))
}

/// A test tab.
pub type TestTab = Tab<TestShell>;

#[cfg(test)]
/// A tab on `binance`/`BTCUSDT` showing 50-tick bars, its paper journaling
/// under its own directory: two tabs pointed at one folder read each other's
/// trades.
pub fn tab() -> TestTab {
    open_tab("binance", "BTCUSDT")
}

#[cfg(test)]
fn open_tab(feed_id: &str, symbol: &str) -> TestTab {
    static NEXT_DIR: AtomicU32 = AtomicU32::new(0);
    let dir = crate::scratch::thread_dir("tab-test");
    let dir = dir.join(NEXT_DIR.fetch_add(1, Ordering::Relaxed).to_string());
    Tab::new(
        0,
        feed_id.to_owned(),
        symbol.to_owned(),
        TICK.of(50),
        FakePort::default(),
        dir,
        crate::tab_core::test_now(),
    )
}

#[cfg(test)]
/// A tab on `feed_id`/`symbol` with its asset's bubble settings applied as the
/// window applies them when it opens: the look the feed declares, if any.
pub fn tab_on(config: &AppConfig, feed_id: &str, symbol: &str) -> TestTab {
    let mut tab = open_tab(feed_id, symbol);
    let store = AssetBubblesStore::default().shared();
    tab.bind_asset_bubbles(config, &store);
    tab
}

#[cfg(test)]
/// A tab holding `count` one-trade bars, as a feed's backfill leaves it:
/// `Tick(1)` bars settled, the feed drained.
pub fn tab_with_history(count: u64) -> TestTab {
    let mut tab = tab();
    tab.flow_pane.spec.retain(TICK.of(1));
    tab.apply_spec_changes();
    tab.apply_spec_changes();
    let trades = (1..=count).map(trade).collect();
    tab.port.events.push_back(FeedEvent::Backfilled(trades));
    tab.drain_feed(0);
    assert_eq!(tab.flow_pane.series.state.bars().len() as u64, count);
    tab
}

/// Make `session` the tab's source with no worker behind it: the state plays
/// the session, the port publishes the playhead of a fresh run over it.
pub fn play_detached(tab: &mut TestTab, session: Session) {
    let playhead = Playhead::new(&session.trades, PlaybackConfig::default());
    let playback = Playback {
        position_ms: playhead.position_ms(),
        start_ms: playhead.start_ms(),
        end_ms: playhead.end_ms(),
        played: playhead.cursor(),
        total: playhead.total(),
        speed: playhead.speed(),
        playing: playhead.is_playing(),
        finished: playhead.is_finished(),
        rewinds: 0,
        rewind_target_ms: playhead.position_ms(),
    };
    tab.port.playback = Some(playback);
    tab.link.replay = Some(ReplayView {
        session: std::sync::Arc::new(session),
        status: playback,
        result: None,
    });
}

/// Move the published playhead, as a worker's forward play would; the tab
/// hears it at its next [`Tab::tell_feed`].
pub fn set_position_ms(tab: &mut TestTab, position_ms: i64) {
    if let Some(playback) = tab.port.playback.as_mut() {
        playback.position_ms = position_ms;
    }
}
