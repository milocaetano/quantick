//! The window as the shell its tabs run in: the chart pane, the feed port,
//! the paper desk and the canvas state a tab holds here, the feed host and
//! runtimes behind them, and the tab's painters ([`canvas`]). The tab pulls
//! and asks through its [`FeedPort`]; the window reads the port once a tick
//! and tells the tab's state ([`TabShell::reading`]).

use std::path::{Path, PathBuf};

use crate::pane::{PaneIndex, PaneSide};
use eframe::egui;
use smallvec::SmallVec;

use crate::paper_trading::PaperTrading;
use quantick_feed::{FeedHandle, FeedPort, ReplayRequest};
use quantick_session::feed_state::{FeedHooks, FeedReading};
use quantick_session::tab_core::source::RecordingNote;
use quantick_session::tab_shell::{OpenedFeed, TabShell};
use quantick_stores::config::{MetaTraderSettings, ProviderKind};

/// The window's shell: what every tab in it holds.
pub(crate) enum EguiShell {}

/// A tab in this window: `quantick_session::tab::Tab` instantiated over the
/// window's shell, the one instantiation the window holds.
pub(crate) type Tab = quantick_session::tab::Tab<EguiShell>;

pub(crate) mod canvas;
mod orderflow_read;
pub(crate) use orderflow_read::visit_orderflow_panes;

/// What the painter and the pointer keep of one tab's canvas between frames:
/// the floating charts, the pane menus, the bands drawn last and the pane a
/// paper drag belongs to. Only paint and input read it.
#[derive(Default)]
pub(crate) struct CanvasUi {
    /// The floating chart held by its grip or an edge, and what letting go
    /// or its own window asked for.
    pub(crate) floats: crate::floating_panes::FloatingPanes,
    /// The charts' ⋯ menus, their strips and the remove dialog.
    pub(crate) menus: crate::pane_menu::PaneMenus,
    /// Every pane band the last drawn frame laid out, header to strip.
    pub(crate) drawn_bands:
        SmallVec<[(PaneSide, egui::Rect); crate::canvas_layout::MAX_CANVAS_PANES]>,
    /// Which pane the order-entry gesture belonged to last frame.
    ///
    /// Only consulted while a paper drag is in progress: the pointer may
    /// wander out of the pane that owns the grabbed line — or into another
    /// one — and the price under the drag must keep being read against the
    /// scale the gesture started on. Between gestures the pointer decides
    /// afresh every frame, so this never pins anything.
    pub(crate) paper_drag_pane: Option<PaneIndex>,
    #[cfg(test)]
    pub(crate) canvas_divider: Option<egui::Rect>,
    #[cfg(test)]
    pub(crate) context_dividers: SmallVec<[egui::Rect; crate::canvas_layout::MAX_CONTEXT_PANES]>,
    #[cfg(test)]
    pub(crate) collapsed_rail: Option<egui::Rect>,
}

impl CanvasUi {
    /// The flow column's rail, while that column is the folded one.
    #[cfg(test)]
    pub(crate) fn flow_rail(
        &self,
        canvas: &quantick_session::tab::layout::TabCanvas,
    ) -> Option<egui::Rect> {
        canvas.folds().1.then_some(self.collapsed_rail).flatten()
    }

    /// Hold a floating chart as the `QUANTICK_CANVAS_HOLD` hook asks.
    #[cfg(any(feature = "scenario-harness", test))]
    pub(crate) fn hold_from_hook(&mut self, canvas: &quantick_session::tab::layout::TabCanvas) {
        let held = quantick_shell_runtime::canvas_hooks::hold_from_hook(
            &canvas.state,
            || quantick_feed::hooks::captured::var("QUANTICK_CANVAS_HOLD").unwrap_or_default(),
            canvas.last_canvas,
            self.floats.pinned.is_some(),
        );
        if let Some((held, (x, y))) = held {
            self.floats.held = Some(held);
            self.floats.pinned = Some(egui::pos2(x, y));
        }
    }
}

impl TabShell for EguiShell {
    type Threads = quantick_feed::worker_threads::OsThreads;
    type Flow = crate::orderflow_view::OrderflowView;
    type Pane = crate::pane::ChartPane;
    type Port = FeedPort;
    type Desk = PaperTrading;
    type Ui = CanvasUi;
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
        quantick_feed::spawn(source, mt, quantick_shell_runtime::paper_home::shelf_dir())
    }
    fn spawn_plugin(plugin_id: &str, symbol: &str) -> FeedHandle {
        quantick_feed::plugin::spawn_registered(plugin_id, symbol)
    }
    fn reveal(dir: &Path) {
        quantick_platform::folders::reveal(dir);
    }
    fn shelf() -> Option<PathBuf> {
        quantick_shell_runtime::paper_home::shelf_dir()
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

#[cfg(any(feature = "scenario-harness", test))]
quantick_feed::hooks::declare_hooks!["QUANTICK_CANVAS_HOLD"];
