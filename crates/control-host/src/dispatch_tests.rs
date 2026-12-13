use super::*;
use quantick_control::limits::CONTROL_MAX_BUFFERED_RESPONSE_SLOTS;

#[test]
fn global_response_slots_enforce_the_reviewed_buffer_bound() {
    assert_eq!(
        CONTROL_MAX_BUFFERED_RESPONSE_SLOTS * quantick_control::limits::CONTROL_MAX_RESPONSE_BYTES,
        quantick_control::limits::CONTROL_MAX_BUFFERED_RESPONSE_BYTES
    );
    let in_flight = AtomicUsize::new(0);
    for _ in 0..CONTROL_MAX_BUFFERED_RESPONSE_SLOTS {
        assert!(try_reserve_in_flight(
            &in_flight,
            CONTROL_MAX_BUFFERED_RESPONSE_SLOTS
        ));
    }
    assert!(!try_reserve_in_flight(
        &in_flight,
        CONTROL_MAX_BUFFERED_RESPONSE_SLOTS
    ));
}

#[test]
fn cancellation_prevents_even_a_later_dispatch() {
    let state = DispatchState::default();
    assert!(state.cancel_before_start());
    assert!(!state.try_start());
    assert!(!state.has_started());
    assert!(state.cancel_before_start());
}

#[test]
fn dispatch_cannot_be_reported_as_cancelled() {
    let state = DispatchState::default();
    assert!(state.try_start());
    assert!(!state.cancel_before_start());
    assert!(state.has_started());
    assert!(!state.try_start());
}

#[test]
fn interruption_advice_distinguishes_started_mutations_and_read_only_calls() {
    for (read_only, retryable) in [(false, false), (true, true)] {
        let state = DispatchState::default();
        assert!(state.try_start());
        let error = state.interrupted(quantick_control::error::codes::TIMEOUT, read_only);
        assert_eq!(error.retryable, retryable);
        assert_eq!(
            error.context.details.as_ref().unwrap()["outcome"],
            "unknown"
        );
        if !read_only {
            assert!(!error.context.next_steps.is_empty());
        }
    }
}

#[test]
fn simultaneous_cancel_and_dispatch_have_exactly_one_winner() {
    for _ in 0..32 {
        let state = std::sync::Arc::new(DispatchState::default());
        let barrier = std::sync::Arc::new(std::sync::Barrier::new(2));
        let contender = std::sync::Arc::clone(&state);
        let ready = std::sync::Arc::clone(&barrier);
        let dispatch = std::thread::spawn(move || {
            ready.wait();
            contender.try_start()
        });
        barrier.wait();
        let cancelled = state.cancel_before_start();
        assert_ne!(cancelled, dispatch.join().unwrap());
        assert_eq!(state.has_started(), !cancelled);
    }
}
