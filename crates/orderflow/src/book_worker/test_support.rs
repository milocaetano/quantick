//! The book worker's test-side reach: its published book, a constructor on
//! a test's threads and its barrier, for this crate's tests and, under the
//! `test-support` feature, for the tests of a crate that drives it; and the
//! native tape's settings and requests the engine's and the worker's tests
//! both hold a tape with.

use super::{BookCommand, BookPublished, BookWorker, WorkerProgress};

/// A flush the worker never acknowledged: the failure of the test that called it.
#[allow(clippy::panic, reason = "test barrier: an unacknowledged flush fails")]
fn fail(message: &str) -> ! {
    panic!("{message}")
}

/// A test whose book worker panicked fails, whoever else survived it.
impl Drop for BookWorker {
    fn drop(&mut self) {
        if self.fell() && !self.fall_expected && !std::thread::panicking() {
            fail("the book worker panicked during this test; its message is above");
        }
    }
}

impl BookWorker {
    /// This test makes the worker panic itself.
    pub fn expect_fall(&mut self) {
        self.fall_expected = true;
    }

    pub fn published(&self) -> BookPublished {
        self.publication().book
    }

    /// The production consumer, unstarted, on a test's threads, so a fixture
    /// can finish its first ordinary send and sample before admission starts.
    pub fn prepared_for_test(
        symbol: &str,
        progress: WorkerProgress,
    ) -> (Self, impl FnOnce() + Send + 'static) {
        Self::prepared::<quantick_backpressure::worker::test_threads::TestThreads>(symbol, progress)
    }

    /// A worker that applies nothing, and the commands sent to it in order:
    /// what a pane asks for, paint by paint.
    pub fn recording_for_test() -> (Self, std::sync::mpsc::Receiver<BookCommand>) {
        use super::{Arc, BOOK_COMMAND_QUEUE, BookPublication, Mutex, fold_parked, sync_channel};
        use quantick_backpressure::worker::test_threads::TestThreads;
        let (sender, sent) = sync_channel(BOOK_COMMAND_QUEUE);
        let progress = WorkerProgress::on::<TestThreads>();
        let worker = Self {
            commands: progress.bind_merging(sender, fold_parked),
            published: Arc::new(Mutex::new(BookPublication::initial())),
            fall_expected: false,
        };
        (worker, sent)
    }

    /// Block until every command sent before this call has been applied and
    /// published. A flush the worker never acknowledged is this call's
    /// failure, named here.
    pub fn flush(&self) {
        use quantick_backpressure::worker::barrier;
        let (ack_tx, ack_rx) = std::sync::mpsc::channel();
        self.send(BookCommand::Flush(ack_tx));
        if let Err(why) = barrier::await_reply(&self.commands, &ack_rx) {
            fail(&barrier::unacknowledged("book worker", why).to_string());
        }
    }
}

/// The native tape's settings over a lane of `window_ms`, its book drawn,
/// time-averaged and previewed with `averaging`.
#[cfg(test)]
pub(crate) fn native_tape_config(averaging: bool, window_ms: i64) -> crate::HeatmapConfig {
    crate::HeatmapConfig {
        enabled: true,
        show_depth: false,
        show_aggressions: true,
        price_grouping: rust_decimal::Decimal::from(2),
        live_lane: crate::LiveLaneStyle {
            enabled: true,
            show_depth: true,
            show_aggressions: true,
            native_tape: true,
            depth_time_averaging: averaging,
            forward_book_preview: averaging,
            window: crate::LaneWindow::Fixed { ms: window_ms },
            ..Default::default()
        },
        volume_dots: crate::config::VolumeDotStyle {
            enabled: true,
            ..Default::default()
        },
        ..Default::default()
    }
}

/// The request for `closed` bars from `first_bar_index` on and the
/// `partial` one, on `price_range`: with a partial bar it reaches the newest
/// bar and draws the native lane up to `latest_ms`, bars of `bar_ms`.
#[cfg(test)]
pub(crate) fn native_tape_request(
    (first_bar_index, revision): (usize, u64),
    (closed, partial): (Vec<quantick_engine::Bar>, Option<quantick_engine::Bar>),
    (latest_ms, bar_ms): (i64, i64),
    price_range: (f64, f64),
) -> crate::engine::ProjectionRequest {
    let newest = partial.is_some();
    let lane_open = partial.as_ref().map_or(latest_ms, |bar| bar.open_time);
    crate::engine::ProjectionRequest {
        timeline_revision: revision,
        first_bar_index,
        zoom_slots: 0,
        closed,
        partial,
        lane: newest,
        on_newest_bar: newest,
        lane_reference_ms: Some(bar_ms),
        lane_now_ms: Some(latest_ms),
        lane_end_cap_ms: None,
        price_range,
        dot_zoom: Some(crate::projection::DotZoom {
            native_tape: true,
            tape_window_ms: 100,
            tape_level_ticks: 1,
            candle_level_ticks: 1,
            lane_bars: vec![(lane_open, latest_ms)],
            tape_lead_share: 0.0,
        }),
    }
}
