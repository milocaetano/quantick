//! The window as the shell its tabs run in: the chart pane, the feed port,
//! the paper desk and the canvas state a tab holds here, and the feed host
//! and runtimes behind them. The tab pulls and asks through its
//! [`FeedPort`]; the window reads the port once a tick and tells the tab's
//! state ([`TabShell::reading`]).

use std::path::PathBuf;

use crate::config::{MetaTraderSettings, ProviderKind};
use crate::paper_trading::PaperTrading;
use quantick_feed::{FeedHandle, FeedPort, ReplayRequest};
use quantick_session::feed_state::{FeedHooks, FeedReading};
use quantick_session::tab_core::source::RecordingNote;
use quantick_session::tab_shell::{OpenedFeed, TabShell};

/// The window's shell: what every tab in it holds.
pub(crate) enum EguiShell {}

/// A tab in this window: the tab over the window's shell.
pub(crate) type Tab = crate::tab::Tab<EguiShell>;

impl TabShell for EguiShell {
    type Threads = crate::worker_progress::OsThreads;
    type Flow = crate::orderflow_view::OrderflowView;
    type Pane = crate::pane::ChartPane;
    type Port = FeedPort;
    type Desk = PaperTrading;
    type Ui = crate::tab::layout::CanvasUi;
    type Handle = FeedHandle;
    type Recording = ReplayRequest;

    fn open(handle: FeedHandle) -> OpenedFeed<FeedPort> {
        let (port, recording) = FeedPort::open(handle);
        let reading = Self::reading(&port);
        OpenedFeed {
            port,
            recording,
            reading,
        }
    }
    fn reading(port: &FeedPort) -> FeedReading {
        FeedReading {
            capabilities: port.capabilities(),
            latency: port.latency(),
            playback: port.playback(),
        }
    }
    fn hooks() -> FeedHooks {
        FeedHooks {
            forced_stall: quantick_feed::stall::forced_from_env(),
            demo_gap_ms: quantick_feed::demo_gap_ms(),
            forced_latency: quantick_feed::forced_latency_split(),
        }
    }
    fn detach_recording(port: &mut FeedPort) {
        port.detach_recording();
    }
    fn desk(trades_dir: PathBuf) -> PaperTrading {
        PaperTrading::with_trades_dir(trades_dir)
    }
    fn describe(recording: &ReplayRequest) -> RecordingNote {
        RecordingNote {
            label: recording.session.label(),
            file: recording.session.path.display().to_string(),
            trades: recording.session.trades.len(),
            speed: recording.options.speed,
        }
    }
    fn spawn_recording(recording: ReplayRequest, mt: &MetaTraderSettings) -> FeedHandle {
        let source = quantick_feed::FeedSource::Replay(Box::new(recording));
        quantick_feed::spawn(source, mt, crate::paper_home::shelf_dir())
    }
    fn spawn_plugin(plugin_id: &str, symbol: &str) -> FeedHandle {
        quantick_feed::plugin::spawn_registered(plugin_id, symbol)
    }
    fn shelf() -> Option<PathBuf> {
        crate::paper_home::shelf_dir()
    }
    fn spawn_live(
        provider: ProviderKind,
        symbol: &str,
        mt: &MetaTraderSettings,
        shelf: Option<PathBuf>,
    ) -> FeedHandle {
        quantick_feed::spawn_live(provider, symbol, mt, shelf)
    }
}

/// A Binance-capable handle on `events` whose other channels are closed, for
/// a tab test that needs a feed and nothing it says.
#[cfg(test)]
pub(crate) fn test_handle(
    events: tokio::sync::mpsc::Receiver<quantick_feed::FeedEvent>,
) -> FeedHandle {
    use tokio::sync::mpsc;
    let (_book, book_events) = mpsc::channel(8);
    let (commands, _) = mpsc::channel(8);
    FeedHandle {
        events,
        book_events,
        notices: quantick_feed::silent_notices(),
        capabilities: quantick_feed::fixed_capabilities(ProviderKind::Binance.capabilities()),
        latency: quantick_feed::unsplit_latency(),
        commands,
        replay: None,
    }
}

/// Make `recording`, with no worker behind it, `tab`'s source without an
/// attach: the state plays its session, the port its playhead.
#[cfg(test)]
pub(crate) fn play_detached(tab: &mut Tab, recording: quantick_feed::ReplayLink) {
    quantick_feed::replay::test_support::play_on(&mut tab.port, &recording);
    tab.link.replay = Some(quantick_session::feed_state::ReplayView {
        session: recording.session,
        status: recording.status.reading(),
    });
}
