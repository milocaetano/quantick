//! A frame the off-thread workers and the wall clock cannot move.
//!
//! The book worker publishes between frames whenever the host gets round
//! to it, and that publication moves the lane divider, the price scale and
//! whatever is anchored to them. The frame clock is real time, so a loaded
//! host also changes what the time-fed readouts measure. A test that reads
//! a position in one frame and acts on it in the next is then a test of
//! the scheduler. These helpers take both out: every tab's tape is flushed
//! before the frame, and a pinned context's frames advance a fixed step
//! while its wall clock stands still.
use super::*;

/// The fixed step a pinned context's frames advance: one 60 Hz frame.
const SETTLED_FRAME_STEP: std::time::Duration = std::time::Duration::from_millis(16);

pub(super) fn frame_clock_id() -> egui::Id {
    egui::Id::unique("quantick-test-fixed-frame-clock")
}

/// From now on, every frame driven on `ctx` by the shared drivers sees a
/// clock that advances [`SETTLED_FRAME_STEP`] per frame instead of
/// `Instant::now()`, and a wall clock (`metrics::wall_clock_ms`) that stands
/// at the pin: what the app measures in real time, the empty feed's overlay
/// delay or a stall, never ages with how loaded the host is. Idempotent.
pub(super) fn pin_frame_clock(ctx: &egui::Context) {
    ctx.data_mut(|data| {
        let real = || (Instant::now(), quantick_feed::clock::wall_clock_ms());
        data.get_temp_mut_or_insert_with(frame_clock_id(), real);
    });
}

/// The instant the next frame on `ctx` runs at: the pinned clock's next
/// step, or the real one when the context was never pinned. The thread's
/// wall clock follows the context, so no frame reads another context's pin.
pub(super) fn frame_instant(ctx: &egui::Context) -> Instant {
    let pinned = ctx.data_mut(|data| {
        let (at, wall_ms) = data.get_temp::<(Instant, i64)>(frame_clock_id())?;
        let next = (at + SETTLED_FRAME_STEP, wall_ms);
        data.insert_temp(frame_clock_id(), next);
        Some(next)
    });
    quantick_shell_runtime::metrics::pin_wall_clock(pinned.map(|(_, wall_ms)| wall_ms));
    pinned.map_or_else(Instant::now, |(at, _)| at)
}

/// Wait for every tab's book worker and journal read, and adopt what it published, so the
/// next frame lays out from a publication the test chose, not the host.
pub(super) fn settle_workers(app: &mut QuantickApp) {
    for tab in app.runtime.tabs.iter_mut() {
        tab.tape_mut().flush_for_test();
        tab.paper.land_report();
    }
}

/// Pin the clock, settle the workers, frame, then settle and frame once
/// more so anything the first frame sent the workers is on screen too.
/// Returns the settle frame's output.
pub(super) fn settled_frame(h: &mut AppHarness) -> egui::FullOutput {
    pin_frame_clock(&h.ctx);
    for _ in 0..2 {
        settle_workers(h.state_mut());
        h.step();
    }
    h.output().clone()
}
