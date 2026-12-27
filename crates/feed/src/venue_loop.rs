//! The command side of a streaming venue's feed loop, as a pure decision.
//!
//! Binance and Hyperliquid run the same loop shape: a reconnecting trade stream
//! the venue crate owns, plus two side tasks the loop starts and stops on the
//! UI's behalf — a depth capture and a candle fetch. Each side task is a slot
//! that is either free or busy, and every UI command is answered by looking at
//! those two slots. That decision is the part both venues share, so it lives
//! here once and is tested without a runtime: the loop *observes* whether a
//! task is still running (a `JoinHandle` question only the driver can ask) and
//! hands the answer in; [`plan_command`] says what to do; the driver does it.
//!
//! What differs per venue — how history is paged, what the log lines carry,
//! how a depth task is started — stays in the venue's own driver.

use super::FeedCommand;

/// Whether a side task the loop started is still at work.
///
/// Observed by the driver from its task handle rather than tracked here: a
/// task can end by itself (a depth loop that gave up, a fetch that finished),
/// and only the handle knows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Slot {
    /// No task, or one that already ended.
    Free,
    /// A task is running and owns the slot.
    Busy,
}

impl Slot {
    /// The slot a possibly-absent task occupies, given whether it finished.
    pub(crate) fn observe(task_finished: Option<bool>) -> Self {
        match task_finished {
            Some(false) => Self::Busy,
            Some(true) | None => Self::Free,
        }
    }
}

/// What the driver does with one UI command.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum CommandPlan {
    /// Page older trades back from the earliest one held.
    LoadOlder { count: usize },
    /// Start a candle fetch in the free slot.
    StartOhlcv {
        interval_ms: i64,
        span_ms: i64,
        slice_ms: Option<i64>,
        before_ms: Option<i64>,
    },
    /// Answer a candle request with `Refused`: one fetch at a time, and the
    /// one in flight already answers.
    /// Tagged with the interval asked for, so the reply finds the series
    /// that is waiting on it.
    RefuseOhlcv {
        interval_ms: i64,
        span_ms: i64,
        before_ms: Option<i64>,
    },
    /// A capture is already running; leave it alone.
    KeepBook { initial_generation: u64 },
    /// Reap whatever occupies the depth slot (logged with `stop_reason`),
    /// then start a capture at `initial_generation`.
    ReplaceBook {
        initial_generation: u64,
        stop_reason: &'static str,
    },
    /// Stop the capture, if any.
    StopBook { reason: &'static str },
    /// The chart kept its prints across a reconnect: page older from its
    /// oldest one, not from this session's opening.
    PageFrom { oldest_id: u64 },
    /// A command a live venue has no use for (replay transport).
    Ignore,
    /// The UI dropped its command sender: the loop ends.
    Shutdown,
}

/// Decide what one received command means, given the two side-task slots.
///
/// `None` is the closed command channel.
pub(crate) fn plan_command(cmd: Option<FeedCommand>, book: Slot, ohlcv: Slot) -> CommandPlan {
    match cmd {
        None => CommandPlan::Shutdown,
        Some(FeedCommand::LoadOlder { count }) => CommandPlan::LoadOlder { count },
        Some(FeedCommand::FetchOhlcv {
            interval_ms,
            span_ms,
            slice_ms,
            before_ms,
        }) => match ohlcv {
            Slot::Busy => CommandPlan::RefuseOhlcv {
                interval_ms,
                span_ms,
                before_ms,
            },
            Slot::Free => CommandPlan::StartOhlcv {
                interval_ms,
                span_ms,
                slice_ms,
                before_ms,
            },
        },
        Some(FeedCommand::SetBookCapture {
            enabled: true,
            initial_generation,
        }) => match book {
            Slot::Busy => CommandPlan::KeepBook { initial_generation },
            // Reap a task that ended by itself before replacing it.
            Slot::Free => CommandPlan::ReplaceBook {
                initial_generation,
                stop_reason: "finished_before_enable",
            },
        },
        Some(FeedCommand::SetBookCapture { enabled: false, .. }) => {
            CommandPlan::StopBook { reason: "disabled" }
        }
        Some(FeedCommand::RestartBookCapture { initial_generation }) => CommandPlan::ReplaceBook {
            initial_generation,
            stop_reason: "restart",
        },
        // Transport commands belong to a recorded session; a live venue has no
        // playhead to move. Ignored rather than refused — the UI only shows the
        // transport while a replay is the source.
        Some(FeedCommand::Replay(_)) => CommandPlan::Ignore,
        // A venue that replays its own recent window has nothing to refill:
        // the tab's resume floor already filters that window. It drops the
        // prints older than the chart too, so paging starts at the chart.
        Some(FeedCommand::ResumeAfter(seam)) => match seam.oldest_id {
            Some(oldest_id) => CommandPlan::PageFrom { oldest_id },
            None => CommandPlan::Ignore,
        },
    }
}

/// Whether a candle reply frees the fetch slot.
///
/// Only the closing slice does. A run still walking backwards through the span
/// is one fetch, however many replies it makes, and letting a second one start
/// beside it would spend the same rate budget twice.
pub(crate) fn ohlcv_reply_frees_slot(slice: quantick_sources::ohlcv::OhlcvSlice) -> bool {
    slice.is_last()
}

/// The drivers' one effect primitive: send a message, turning a closed channel
/// (the UI is gone) into the loop's `Break`.
pub(crate) async fn send_or_break<T>(
    channel: &tokio::sync::mpsc::Sender<T>,
    message: T,
) -> std::ops::ControlFlow<()> {
    if channel.send(message).await.is_err() {
        std::ops::ControlFlow::Break(())
    } else {
        std::ops::ControlFlow::Continue(())
    }
}

/// The reply to a candle request at an interval the venue serves no candles
/// at. Answered, never silent: the caller's spinner keys on the closing reply.
/// Empty and short — the venue was not asked, so nothing is claimed about its
/// record, and the caller asks again later rather than calling it exhausted.
pub(crate) fn answer_unsupported_interval(
    venue: &'static str,
    symbol: String,
    interval_ms: i64,
    reply: tokio::sync::mpsc::Sender<(
        i64,
        Vec<quantick_engine::Bar>,
        quantick_sources::ohlcv::OhlcvSlice,
    )>,
) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        tracing::warn!(
            target: "quantick::app",
            schema_version = 1_u8,
            event_code = "OHLCV_UNSUPPORTED_INTERVAL",
            venue,
            symbol,
            interval_ms,
            action = "answer_empty",
            "the venue serves no candles at this interval"
        );
        let unsupported = quantick_sources::ohlcv::OhlcvSlice::Last { complete: false };
        let _ = reply.send((interval_ms, Vec::new(), unsupported)).await;
    })
}

#[cfg(test)]
#[path = "venue_loop_tests.rs"]
mod venue_loop_tests;
