//! A tab on a test shell, for this crate's tests: a feed port the test
//! queues events on, a pane and its order flow on the test host's threads,
//! and a paper desk journaling under a scratch directory.

use std::collections::VecDeque;
use std::convert::Infallible;
use std::ops::{Deref, DerefMut};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};

use quantick_backpressure::envelope::INDICATOR_EVENT_QUEUE;
use quantick_backpressure::worker::test_threads::{TestThreads, monotonic};
use quantick_chart::geometry::PixelRect;
use quantick_chart::indicator_session::IndicatorWorker;
use quantick_chart::state::{BarConfiguration, BarSpec};
use quantick_chart::style::ChartStyle;
use quantick_engine::Trade;
use quantick_layers::ChartLayer;
use quantick_orderbook::DepthEvent;
use quantick_orderflow::{ConfigDoor, HeatmapConfig};
use quantick_paper::account::PaperAccount;
use quantick_sources::config::{MetaTraderSettings, ProviderKind};
use quantick_sources::feed_event::{FeedEvent, FeedNotice};
use quantick_sources::link_port::{LinkPort, Pull};
use quantick_sources::link_request::{Delivery, LinkRequest};
use rust_decimal::Decimal;
use std::collections::BTreeMap;

use super::Tab;
use crate::feed_state::{FeedHooks, FeedReading};
use crate::pane_core::{Drawings, PaneCore, PaneFlow};
use crate::pane_flow::OrderflowPane;
use crate::pane_live_trade::PrintPaper;
use crate::pane_stack::{StackPane, TabPane};
use crate::paper::TabPaper;
use crate::tab_core::source::RecordingNote;
use crate::tab_shell::{OpenedFeed, TabDesk, TabShell};

/// A feed the test speaks through: queued events and notices, and whether
/// the event channel is closed behind them.
#[derive(Default)]
pub(crate) struct FakePort {
    pub(crate) events: VecDeque<FeedEvent>,
    pub(crate) events_closed: bool,
    pub(crate) notices: VecDeque<FeedNotice>,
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
        Pull::Empty
    }
    fn next_notice(&mut self) -> Option<FeedNotice> {
        self.notices.pop_front()
    }
    fn request(&mut self, _request: LinkRequest) -> Delivery {
        Delivery::Sent
    }
}

/// The order-flow view a test pane hears its prints through.
pub(crate) struct TestFlow(OrderflowPane<TestThreads>);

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
    fn observe_tape_price_grid(&mut self, step: Decimal, reference_price: Option<Decimal>) {
        self.0.observe_tape_price_grid(step, reference_price);
    }
    fn reset_flow_executions(&mut self) {
        self.0.reset_flow_executions();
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
pub(crate) struct TestPane(PaneCore<TestThreads, TestFlow>, Option<PixelRect>);

impl TestPane {
    /// Where the last frame painted this pane, as the window would publish it.
    pub(crate) fn drawn_at(&mut self, area: PixelRect) {
        self.1 = Some(area);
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
        open(id, BarSpec::Time(interval_ms.max(1)).into(), None)
    }
    fn reset_series_with(&mut self, keep_readings: bool) {
        self.0.reset_series_with(keep_readings);
    }
    fn visible_slots(&self) -> Option<(usize, usize)> {
        None
    }
    fn drawn_area(&self) -> Option<PixelRect> {
        self.1
    }
    fn forget_lane_divider(&mut self) {}
    fn apply_layer_states(&mut self, _states: &BTreeMap<ChartLayer, bool>) {}
    fn inherit_layer_states(&mut self, _from: &Self, _style: &ChartStyle) {}
}

/// A pane on `spec` with no marks and the default layer catalog.
fn open(id: u64, spec: BarConfiguration, flow: Option<TestFlow>) -> TestPane {
    let worker =
        IndicatorWorker::start::<TestThreads>(monotonic(), INDICATOR_EVENT_QUEUE, str::to_owned);
    let drawings = Drawings::default();
    TestPane(
        PaneCore::new(id, spec, flow, worker, drawings, Default::default()),
        None,
    )
}

/// The paper desk a test tab trades on.
pub(crate) struct TestDesk(TabPaper<PaperAccount>);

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
/// feed, and it plays no recording.
pub(crate) enum TestShell {}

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
            port: handle,
            recording: None,
            reading,
        }
    }
    fn reading(_port: &FakePort) -> FeedReading {
        FeedReading {
            capabilities: ProviderKind::Binance.capabilities(),
            latency: None,
            playback: None,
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
    fn spawn_plugin(_plugin_id: &str, _symbol: &str) -> FakePort {
        FakePort::default()
    }
    fn reveal(_dir: &Path) {}
    fn shelf() -> Option<PathBuf> {
        None
    }
    fn spawn_live(
        _provider: ProviderKind,
        _symbol: &str,
        _mt: &MetaTraderSettings,
        _shelf: Option<PathBuf>,
    ) -> FakePort {
        FakePort::default()
    }
}

/// A test tab.
pub(crate) type TestTab = Tab<TestShell>;

/// A tab on `binance`/`BTCUSDT` showing 50-tick bars, its paper journaling
/// under its own directory: two tabs pointed at one folder read each other's
/// trades.
pub(crate) fn tab() -> TestTab {
    static NEXT_DIR: AtomicU32 = AtomicU32::new(0);
    let dir = crate::scratch::thread_dir("tab-test");
    let dir = dir.join(NEXT_DIR.fetch_add(1, Ordering::Relaxed).to_string());
    Tab::new(
        0,
        "binance".to_owned(),
        "BTCUSDT".to_owned(),
        BarSpec::Tick(50),
        FakePort::default(),
        dir,
        crate::tab_core::test_now(),
    )
}
