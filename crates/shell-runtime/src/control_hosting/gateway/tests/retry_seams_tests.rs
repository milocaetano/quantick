//! Test seams the retry matrix's transport tests stand on.
//!
//! The retry matrix claims, per capability, what a client
//! gets when it retries a dropped call and what it reads to reconcile one it
//! cannot retry. The rows the composed window proves go through the real
//! local gateway — a real socket, the real admission and idempotency store,
//! the real `execute_on_ui` — in the UI crate's `retry_readback_tests`. Two
//! things those tests need that the frame loop cannot give them live here,
//! compiled under `test-support` only:
//!
//! - **Serving the queue by hand, and seeing what it served.** "The retry acted
//!   once" is a statement about how many requests reached the application
//!   thread and got past its refusals, which is exactly what
//!   `UiRequest::started` records. [`ControlAccess::serve_queued_for_test`]
//!   runs each queued request through the same `execute_on_ui` the frame's
//!   drain calls, answers it the same way, and reports it.
//! - **An action that ran and has not answered.** The unknown-outcome branch of
//!   `gateway/idempotency.rs` is reached only when the application began a
//!   keyed call and had still not answered a full request window after its
//!   deadline. The frame loop always answers in the same breath it acts, so
//!   no production path can hold that state still long enough for a test to
//!   look at it; [`ControlAccess::serve_one_withholding_answer_for_test`]
//!   performs the action and keeps the answer, which is what an application
//!   thread stuck inside a slow action looks like from the response worker.
//!
//! Nothing here is reachable from the binary: the module is declared under
//! `test-support`, which the graph guard admits from a `[dev-dependencies]`
//! table alone.

use std::path::PathBuf;

use crossbeam_channel::Sender;
use quantick_control::error::ControlError;

use quantick_control::wire::WireU64;
use quantick_gateway::Door;

use super::{
    ControlAccess, GatewayLimits, GatewayOptions, GatewayWindow, UiReadExecution, UiRequest,
};

/// One request the application thread took off the queue through a seam.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ServedRequest {
    pub capability_id: String,
    pub request_id: String,
    /// Whether it got past every pre-dispatch refusal — the moment after
    /// which it may have acted, and the flag the idempotency store's
    /// unknown-outcome branch reads.
    pub began: bool,
}

impl ServedRequest {
    fn of(request: &UiRequest) -> Self {
        Self {
            capability_id: request.prepared.envelope.capability_id.as_str().to_owned(),
            request_id: request.prepared.envelope.request_id.as_str().to_owned(),
            began: request.started.has_started(),
        }
    }
}

/// An answer the application produced and has not handed back yet.
///
/// Holding one keeps the response worker's channel open, which is the whole
/// point: the worker cannot tell a withheld answer from an application thread
/// that is still inside the action.
pub struct WithheldAnswer {
    pub served: ServedRequest,
    response: Sender<Result<UiReadExecution, ControlError>>,
    result: Result<UiReadExecution, ControlError>,
}

impl WithheldAnswer {
    /// Hand the answer back, late. `false` means nobody was listening any
    /// more — the response worker gave up and settled without it.
    pub fn deliver(self) -> bool {
        self.response.try_send(self.result).is_ok()
    }
}

impl<W: GatewayWindow + ?Sized> ControlAccess<W> {
    /// Serve everything queued, as the frame's drain would, and say what was
    /// served.
    pub fn serve_queued_for_test(&mut self, app: &mut W) -> Vec<ServedRequest> {
        let mut served = Vec::new();
        while let Some(answer) = self.serve_one_withholding_answer_for_test(app) {
            served.push(answer.served.clone());
            let _ = answer.deliver();
        }
        served
    }

    /// Take the next queued request, run it through the production
    /// `execute_on_ui`, and keep its answer. `None` when nothing is queued.
    pub fn serve_one_withholding_answer_for_test(&mut self, app: &mut W) -> Option<WithheldAnswer> {
        let requests = self.seat.runtime()?.requests.clone();
        let request = requests.try_recv().ok()?;
        let result = self.execute_on_ui(app, &request);
        Some(WithheldAnswer {
            served: ServedRequest::of(&request),
            response: request.response.clone(),
            result,
        })
    }
}

/// One specifically armed operation, observed only after the normal drain replies.
#[derive(Clone, Debug)]
pub(super) struct ObservedCompletion {
    request_id: quantick_control::id::RequestId,
    completed: bool,
}

impl<W: ?Sized + 'static> ControlAccess<W> {
    pub fn arm_completion_for_test(&mut self, request_id: quantick_control::id::RequestId) {
        self.observed_completion = Some(ObservedCompletion {
            request_id,
            completed: false,
        });
    }

    pub(super) fn observe_completion_for_test(
        &mut self,
        request_id: &quantick_control::id::RequestId,
    ) {
        if let Some(observation) = &mut self.observed_completion
            && observation.request_id == *request_id
        {
            observation.completed = true;
        }
    }

    pub fn completed_for_test(&self, request_id: &quantick_control::id::RequestId) -> bool {
        self.observed_completion
            .as_ref()
            .is_some_and(|observation| {
                observation.request_id == *request_id && observation.completed
            })
    }

    pub fn enable_before_write_for_test(
        &mut self,
        repaint: impl Fn() + Send + Sync + 'static,
        descriptor_directory: PathBuf,
        before_write: quantick_gateway::AnswerBeforeWrite,
    ) {
        let options = GatewayOptions {
            limits: GatewayLimits {
                request_queue_capacity: 4,
                ..GatewayLimits::default()
            },
            descriptor_directory: Some(descriptor_directory),
            answer_before_write: Some(before_write),
            ..GatewayOptions::default()
        };
        self.request_enable(repaint, options);
    }
}

/// Every seat transition lands in `settle_door`; which ones close the door
/// is `quantick-gateway`'s seat tests. A closed door bumps the evidence
/// epoch, drops the held capture and forgets the semantic baseline. Run by
/// the UI crate's test over the window's access: only that window has every
/// standard family a gateway is built over.
impl<W: ?Sized + 'static> ControlAccess<W> {
    pub fn assert_a_closed_door_drops_what_came_through_it(mut self) {
        let epoch = self.evidence.epoch();
        self.captures.local_window = Some(WireU64::new(0));
        self.settle_door(Door::Open);
        assert_eq!(
            self.evidence.epoch(),
            epoch,
            "an open door keeps the evidence"
        );
        assert!(self.captures.local_window.is_some());
        self.settle_door(Door::Closed);
        assert!(
            self.evidence.epoch() > epoch,
            "retained bundles are forgotten"
        );
        assert!(self.captures.local_window.is_none());
        assert!(self.semantic_baseline.is_none());
    }
}
