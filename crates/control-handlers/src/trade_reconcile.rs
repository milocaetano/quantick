//! `trade.reconcile.ack`, decided by the route session (`ack_reconcile`).

use quantick_control::error::ControlError;
use quantick_control::registry::{IdempotencyPolicy::Optional, RegistryError};
use quantick_control_host::actions::ActionRegistry;
use quantick_control_host::authority::{Spec, TRADE_MODULE_ID};
use quantick_control_wire::readback::{Readback, TRADE_UNREACHABLE_TEST, journal};
use quantick_paper::route::Refusal;
use quantick_trading::reconcile::ReconcileReport;

use crate::JournalAccess;
use crate::call::{Call, CallCx, CallSpec, dock_call};
use crate::trade::{PaperHost, RETRYABLE, TRADE_PERMISSION_ID};
use crate::trade_account::{actor_of, refusal_error};
use crate::trade_kill::KillInput;

pub const ACK_CAPABILITY_ID: &str = "trade.reconcile.ack";
pub const EVENT_KIND: &str = "trade.reconcile.acked";

pub struct Ack;

impl<H: PaperHost + ?Sized> Call<H> for Ack {
    type Input = KillInput;
    type Answer = ReconcileReport;

    const SPEC: CallSpec = CallSpec::journaled(
        Spec {
            id: ACK_CAPABILITY_ID,
            module: TRADE_MODULE_ID,
            title: "Acknowledge the broker's mismatches",
            description: "Acknowledges every mismatch between the broker and the book persisting now, so entries go again: each is journaled to the real-trades journal as an unattributed broker adjustment with both sides' numbers, and a position's re-bases the book's deal-booked net on the broker's. A changed or new mismatch blocks again; an unread account is never acknowledged. Only the trader's own hand acknowledges (route.agent_cannot_ack_reconcile). Answers trade.account.read's reconcile.",
            permissions: &[TRADE_PERMISSION_ID],
            stale_input_safety: Some("Acknowledging what is acknowledged journals nothing again."),
            posture: RETRYABLE,
            pagination: None,
        },
        EVENT_KIND,
    );

    fn run<A: JournalAccess>(
        _input: KillInput,
        host: &mut H,
        cx: &mut CallCx<'_, A>,
    ) -> Result<ReconcileReport, ControlError> {
        let mut paper = host.paper();
        let route = paper.route_call().ok_or(Refusal::BrokerOff);
        let (mut route, actor) = (route.map_err(refusal_error)?, actor_of(cx.actor));
        route.ack_reconcile(actor).map_err(refusal_error)?;
        Ok(route.read().reconcile)
    }
}

pub fn register<H: PaperHost + ?Sized, A: JournalAccess>(
    registry: &mut ActionRegistry<H, A>,
) -> Result<(), RegistryError> {
    dock_call::<Ack, _, _>(registry)
}

/// How a client reconciles an interrupted ack.
pub const READBACKS: &[Readback] = &[journal(
    ACK_CAPABILITY_ID,
    Optional,
    EVENT_KIND,
    "payload.mismatches",
    "an event after the pre-call cursor lists every mismatch acked",
    &[TRADE_UNREACHABLE_TEST],
)];
