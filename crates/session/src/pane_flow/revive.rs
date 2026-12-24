//! A book worker that fell over is started again, once.
//!
//! Contract: the kept book and prints fall with the worker's thread, so the
//! new one starts empty: the stretch before its first snapshot reads as not
//! captured, never as an empty book. The pane's look and price grid go with
//! it, and capture reads as off, so the tab's next heartbeat makes the feed
//! send a new snapshot ([`crate::tab_core::book::ensure`]). One that falls
//! again within [`SOON`] stays down until the market changes, and says so.

use std::time::{Duration, Instant};

use quantick_backpressure::worker::WorkerThreads;
use quantick_orderflow::book_worker::{BookCommand, BookWorker};
use quantick_orderflow::engine::CaptureStatus;
use quantick_orderflow::kept_screen::Cleared;

use super::OrderflowPane;

/// A second fall this soon after a restart is the same fault, not a new one.
pub(super) const SOON: Duration = Duration::from_secs(60);

/// The restart of this pane's book worker.
#[derive(Debug, Default)]
pub(crate) struct Revival {
    at: Option<Instant>,
    /// It fell again too soon, and that was told.
    pub(super) gave_up: bool,
}

impl<T: WorkerThreads> OrderflowPane<T> {
    /// Start the book worker again if it fell. Cheap while it runs.
    pub(super) fn revive_worker(&mut self) {
        if self.revival.gave_up || !self.worker.fell() {
            return;
        }
        let now = T::now();
        let soon = |at| now.saturating_duration_since(at) < SOON;
        self.revival.gave_up = self.revival.at.is_some_and(soon);
        tracing::error!(
            target: "quantick::app",
            schema_version = 1_u8,
            event_code = "HEATMAP_WORKER_FELL",
            symbol = self.symbol.as_str(),
            action = if self.revival.gave_up { "stay_down" } else { "restart_empty" },
            "the book worker panicked; its kept book and prints are lost"
        );
        if self.revival.gave_up {
            self.show_fallen_worker();
            return;
        }
        self.revival.at = Some(now);
        // A reset not yet sent cannot be: the capture it restarts is gone.
        self.reject_capture_grouping_restart("book_worker_fell");
        self.kept.clear(Cleared::DataRemoved);
        // The pane's rows, not the dead worker's: those may be another market's.
        let rows = self.published.base_price_grouping;
        self.worker = BookWorker::start_live::<T>(&self.symbol).opening_on(rows);
        // First, so no publication goes out on other rows.
        self.worker.send(BookCommand::ApplyGroupingNow(rows));
        self.config.enabled = false;
        let config = Box::new(self.config.clone());
        self.worker.send(BookCommand::ApplyVisualConfig(config));
        if let Some((step, reference_price)) = self.last_tape_price_grid {
            self.worker.send(BookCommand::TapePriceGrid {
                step,
                reference_price,
            });
        }
        self.reset_pending_tape();
    }

    /// A worker that stays down says so, not its last status.
    pub(super) fn show_fallen_worker(&mut self) {
        if self.revival.gave_up {
            self.published.status = CaptureStatus::WorkerDown;
        }
    }
}
