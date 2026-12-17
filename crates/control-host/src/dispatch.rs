//! Bounded request dispatch, cancellation and correlated failure responses.

use quantick_control::envelope::{RequestEnvelope, ResponseEnvelope, ResponseOutcome};
use quantick_control::id::static_id;
use quantick_control::{error::ControlError, id::ErrorCode};
use std::sync::atomic::{AtomicU8, AtomicUsize, Ordering};

const QUEUED: u8 = 0;
const STARTED: u8 = 1;
const CANCELLED: u8 = 2;

/// Reserve one response slot without exceeding the host's configured bound.
pub fn try_reserve_in_flight(counter: &AtomicUsize, limit: usize) -> bool {
    counter
        .fetch_update(Ordering::AcqRel, Ordering::Acquire, |current| {
            (current < limit).then_some(current + 1)
        })
        .is_ok()
}

/// Answer a request with a failure while preserving its correlation identity.
pub fn failure_response(request: &RequestEnvelope, error: ControlError) -> ResponseEnvelope {
    ResponseEnvelope {
        protocol_version: request.protocol_version,
        request_id: request.request_id.clone(),
        instance_id: request.instance_id.clone(),
        capture_revision: None,
        module_revisions: Vec::new(),
        outcome: ResponseOutcome::Failure { error },
        warnings: Vec::new(),
    }
}

/// One shared request state. Cancellation proves no execution only when it
/// wins the same atomic transition the application must win before acting.
#[derive(Debug, Default)]
pub struct DispatchState(AtomicU8);

impl DispatchState {
    pub fn try_start(&self) -> bool {
        self.0
            .compare_exchange(QUEUED, STARTED, Ordering::AcqRel, Ordering::Acquire)
            .is_ok()
    }

    /// True means this request cannot start, including an earlier cancellation.
    pub fn cancel_before_start(&self) -> bool {
        match self
            .0
            .compare_exchange(QUEUED, CANCELLED, Ordering::AcqRel, Ordering::Acquire)
        {
            Ok(_) | Err(CANCELLED) => true,
            Err(_) => false,
        }
    }

    pub fn has_started(&self) -> bool {
        self.0.load(Ordering::Acquire) == STARTED
    }

    /// Classify a missing result after atomically stopping any queued work.
    /// A key is not a promise about a future retry: a bounded terminal record
    /// may expire or be evicted before that retry arrives.
    pub fn interrupted(&self, code: &'static str, read_only: bool) -> ControlError {
        let cancelled = self.cancel_before_start();
        if !cancelled && !read_only {
            return ControlError::outcome_unknown(code);
        }
        let mut error = ControlError::new(
            static_id(ErrorCode::new(code)),
            if cancelled {
                "request cancelled before application dispatch"
            } else {
                "request did not complete; execution may still be in progress"
            },
            true,
        );
        error.context.details = Some(serde_json::json!({
            "outcome": if cancelled { "not_started" } else { "unknown" },
        }));
        error
    }
}

#[cfg(test)]
#[path = "dispatch_tests.rs"]
mod dispatch_tests;
