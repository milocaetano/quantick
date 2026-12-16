//! The indicator worker, on this window's threads and clock; the runtime is
//! `quantick_chart::indicator_session`'s.
#[cfg(test)]
use event_fixture::trade;
pub(crate) use quantick_chart::indicator_session::{
    IndicatorCommand, IndicatorSource, IndicatorWorker, SlotId,
};
#[cfg(test)]
pub(crate) use quantick_chart::indicator_session::{
    IndicatorEvent, LaneProbe, LaneTransport, MAX_LANE_RUNGS, WorkerCommand,
};
#[cfg(test)]
use quantick_engine::Bar;
use quantick_feed::live_envelope::INDICATOR_EVENT_QUEUE;
use quantick_feed::worker_threads::{OsThreads, WorkerProgress};
#[cfg(test)]
use quantick_indicators::Rgba8;
#[cfg(test)]
#[path = "indicator_worker/tests/event_fixture.rs"]
pub(crate) mod event_fixture;

/// Spawn the indicator thread.
#[must_use]
pub(crate) fn spawn() -> IndicatorWorker {
    spawn_with_progress(WorkerProgress::on::<OsThreads>())
}

pub(crate) fn spawn_with_progress(progress: WorkerProgress) -> IndicatorWorker {
    IndicatorWorker::start::<OsThreads>(
        progress,
        INDICATOR_EVENT_QUEUE,
        quantick_stores::script_library::script_title,
    )
}

#[cfg(test)]
mod script_load_tests;

#[cfg(test)]
mod object_event_tests;

/// The bar paint channel end to end: the embedded script, the real worker,
/// the real delta events, the views the renderer reads.
///
/// Every other test in this change proves one link — the buffer, the
/// interpreter, the script's rules, the resolution across views. This is the
/// chain: a trader loading `force_bar.pine` from the menu gets colours on
/// candles, with the script's own defaults, and nothing here stubs a step.
#[cfg(test)]
mod paint_tests;

/// The marker channel end to end, for `exhaustion_reversal.pine`.
///
/// `exhaustion_reversal_semantics.rs` proves the rules against the corpus
/// copy with shrunken windows. This proves the other half: that the script
/// the menu actually offers, run with **its own declared defaults** through
/// the real worker and the real delta events, puts a triangle in the column
/// the renderer reads. A script can be semantically perfect and still reach
/// the chart with nothing on it.
#[cfg(test)]
mod exhaustion_reversal_chain_tests;
