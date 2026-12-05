//! The frame drain's two ceilings and the status channel's reserved capacity.

use std::time::{Duration, Instant};

use crossbeam_channel::bounded;
use quantick_control::limits::{
    CONTROL_MAX_CONNECTIONS, CONTROL_UI_BUDGET_US, CONTROL_UI_MAX_REQUESTS_PER_FRAME,
};

use super::server::activity_status_high_watermark;
use super::{
    GATEWAY_CRITICAL_STATUS_SLOTS_PER_CONNECTION, GATEWAY_STATUS_CAPACITY, drain_bounded_since,
};

#[test]
fn one_frame_never_drains_more_than_the_reviewed_request_ceiling() {
    let (sender, receiver) = bounded(CONTROL_UI_MAX_REQUESTS_PER_FRAME + 2);
    for value in 0..(CONTROL_UI_MAX_REQUESTS_PER_FRAME + 2) {
        sender.send(value).unwrap();
    }
    let mut handled = Vec::new();
    // A start in the future reads as zero elapsed: the budget cannot
    // interfere, so this proves the count ceiling alone, whatever the
    // scheduler does to the test thread.
    let observation = drain_bounded_since(
        &receiver,
        Instant::now() + Duration::from_secs(60),
        0,
        |value| handled.push(value),
    );
    assert_eq!(handled.len(), CONTROL_UI_MAX_REQUESTS_PER_FRAME);
    assert_eq!(receiver.len(), 2);
    assert!(observation.queue_has_more);
    assert!(
        !observation.budget_exceeded,
        "stopping on the count ceiling is not a budget stop"
    );
}

#[test]
fn a_capture_that_exhausts_the_budget_ends_the_frame_drain() {
    // The count ceiling is the deterministic guard; the elapsed-time
    // budget is the authoritative one (plan §10.2). Prove the latter on
    // its own: captures that each cost the whole budget must not run two
    // to a frame, although the count ceiling alone would allow four. A
    // scheduler that preempts the thread for longer than the budget
    // before the first check makes the drain run nothing, which proves
    // nothing either way — try again, a few times.
    let budget = Duration::from_micros(CONTROL_UI_BUDGET_US);
    let mut last = None;
    for _ in 0..5 {
        let (sender, receiver) = bounded(4);
        for value in 0..4 {
            sender.send(value).unwrap();
        }
        let mut handled = 0usize;
        let observation = drain_bounded_since(&receiver, Instant::now(), 0, |_| {
            handled += 1;
            let until = Instant::now() + budget;
            while Instant::now() < until {
                std::hint::spin_loop();
            }
        });
        last = Some((handled, observation, receiver.len()));
        if handled == 1 {
            break;
        }
    }
    let (handled, observation, remaining) = last.expect("at least one attempt ran");
    assert_eq!(
        handled, 1,
        "the second capture must wait for the next frame"
    );
    assert_eq!(observation.processed, 1);
    assert!(observation.budget_exceeded);
    assert!(observation.queue_has_more);
    assert_eq!(remaining, 3);
}

#[test]
fn activity_updates_leave_capacity_for_connection_lifecycle_events() {
    let high_watermark = activity_status_high_watermark(CONTROL_MAX_CONNECTIONS);
    assert_eq!(
        GATEWAY_STATUS_CAPACITY - high_watermark,
        CONTROL_MAX_CONNECTIONS * GATEWAY_CRITICAL_STATUS_SLOTS_PER_CONNECTION
    );
}
