//! The control plane's registries over the running application.

#[cfg(test)]
use crate::app::ControlWindow;
use crate::app::{ChromePort, TabsPort};
use quantick_control_handlers::feed_source::FeedSnapshot;
use quantick_control_handlers::standard::WindowLens;
use quantick_control_wire::interaction::{CursorSnapshot, SelectionSnapshot};
use quantick_control_wire::scene::SceneSnapshot;
use quantick_shell_runtime::control_hosting::feed;

/// The projection registry over the running application: the generic
/// registry with the window's port as its host, which every family docks
/// into.
#[cfg(test)]
pub(crate) type ProjectionRegistry =
    quantick_control_host::projection::ProjectionRegistry<ControlWindow>;

/// The window's lens: the scene, feed and pointer reads and this build.
pub(crate) struct Lens;

impl<P: TabsPort + ChromePort + ?Sized> WindowLens<P> for Lens {
    fn scene(host: &P) -> SceneSnapshot {
        super::scene::scene_snapshot(host)
    }
    fn feed(host: &P, now_ms: Option<i64>) -> FeedSnapshot {
        let reads = host.tab_reads();
        feed::snapshot(reads.tabs(), reads.config(), now_ms)
    }
    fn cursor(host: &P) -> CursorSnapshot {
        super::interaction::active_cursor(host)
    }
    fn selection(host: &P) -> SelectionSnapshot {
        super::interaction::selection_snapshot(host)
    }
}

/// The feed projection driven through the tabs family of a fake window.
#[cfg(test)]
#[path = "feed_tests.rs"]
mod feed_tests;
