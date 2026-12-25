//! The shell a tab runs in: the pane it holds, the feed port it pulls
//! through, the paper desk it trades on and the state its painter keeps,
//! plus the feed openings only the shell can make.
//!
//! Contract: a tab is generic over one [`TabShell`]. The shell owns the
//! threads, channels, environment and paint; the tab owns the decisions and
//! never reads [`TabShell::Ui`]. Owner: `quantick_session`; the window
//! implements the trait once.

use std::ops::DerefMut;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use quantick_backpressure::worker::WorkerThreads;
use quantick_orderbook::DepthEvent;
use quantick_replay::Session;
use quantick_sources::config::{MetaTraderSettings, ProviderKind};
use quantick_sources::link_port::LinkPort;

use crate::feed_state::{FeedHooks, FeedReading};
use crate::pane_core::{PaneCore, PaneFlow};
use crate::pane_flow::OrderflowPane;
use crate::pane_layers::FlowLayers;
use crate::pane_live_trade::PrintPaper;
use crate::pane_stack::TabPane;
use crate::paper::TabPaper;
use crate::tab_core::source::RecordingNote;

/// The types and feed openings one shell gives the tabs it holds.
pub trait TabShell {
    /// The threads a pane's workers run on.
    type Threads: WorkerThreads + 'static;
    /// The order-flow view a pane hears its prints through.
    type Flow: PaneFlow
        + FlowLayers
        + DerefMut<Target = OrderflowPane<Self::Threads>>
        + 'static;
    /// The pane a tab holds, flow and context alike.
    type Pane: TabPane<Threads = Self::Threads, Flow = Self::Flow>
        + DerefMut<Target = PaneCore<Self::Threads, Self::Flow>>;
    /// The running feed's channels.
    type Port: LinkPort<Depth = DepthEvent>;
    /// The paper desk for the tab's market.
    type Desk: TabDesk;
    /// What paint and input keep of the tab between frames.
    type Ui: Default;
    /// A spawned feed whose port the tab has not opened yet.
    type Handle;
    /// A loaded recording the shell can play.
    type Recording;

    /// Open `handle`'s port, with the recording it plays and what it says now.
    fn open(handle: Self::Handle) -> OpenedFeed<Self::Port>;
    /// What the running feed behind `port` says now.
    fn reading(port: &Self::Port) -> FeedReading;
    /// The harness hooks a tab's feed state opens with.
    fn hooks() -> FeedHooks;
    /// Stop reading a detached recording's playhead.
    fn detach_recording(port: &mut Self::Port);
    /// The desk a new tab trades on, journaling under `trades_dir`.
    fn desk(trades_dir: PathBuf) -> Self::Desk;
    /// How a source switch names `recording`.
    fn describe(recording: &Self::Recording) -> RecordingNote;
    /// Spawn a feed that plays `recording`.
    fn spawn_recording(recording: Self::Recording, mt: &MetaTraderSettings) -> Self::Handle;
    /// Spawn the registered plugin `plugin_id` on `symbol`.
    fn spawn_plugin(plugin_id: &str, symbol: &str) -> Self::Handle;
    /// Show `dir` in the system's file browser.
    fn reveal(dir: &Path);
    /// The paper shelf a live spawn is handed.
    fn shelf() -> Option<PathBuf>;
    /// Spawn the live feed `provider` serves `symbol` from.
    fn spawn_live(
        provider: ProviderKind,
        symbol: &str,
        mt: &MetaTraderSettings,
        shelf: Option<PathBuf>,
    ) -> Self::Handle;
}

/// A live feed spawner: [`TabShell::spawn_live`], or the one a test injects.
pub type LiveSpawn<'a, H> =
    dyn FnMut(ProviderKind, &str, &MetaTraderSettings, Option<PathBuf>) -> H + 'a;

/// A feed the shell opened for a tab.
pub struct OpenedFeed<P> {
    /// Its channels.
    pub port: P,
    /// The recording it plays, if it plays one.
    pub recording: Option<Arc<Session>>,
    /// What it says on opening.
    pub reading: FeedReading,
}

/// The paper desk a tab trades on: the tab's simulator, which every print
/// reaches, and the symbol it trades.
pub trait TabDesk: PrintPaper + DerefMut<Target = TabPaper<<Self as PrintPaper>::Account>> {
    /// Trade `symbol` from now on.
    fn set_symbol(&mut self, symbol: &str);
}
