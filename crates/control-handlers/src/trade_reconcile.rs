//! `trade.reconcile.ack`, decided by the route session (`ack_reconcile`).

use quantick_control::error::ControlError;
use quantick_control::registry::{IdempotencyPolicy::Optional, RegistryError};
use quantick_control_host::actions::ActionRegistry;
use quantick_control_host::authority::{Spec, TRADE_MODULE_ID};
use quantick_control_wire::readback::{Readback, TRADE_UNREACHABLE_TEST, journal};
use quantick_paper::route::Refusal;
use quantick_trading::reconcile::ReconcileReport;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::JournalAccess;
use crate::call::{Call, CallCx, CallSpec, dock_call};
use crate::lend::Lend;
use crate::trade::{Paper, RETRYABLE, TRADE_PERMISSION_ID};
use crate::trade_account::{actor_of, refusal_error};

pub const ACK_CAPABILITY_ID: &str = "trade.reconcile.ack";
pub const EVENT_KIND: &str = "trade.reconcile.acked";

pub struct Ack;

/// The `revision` of `trade.account.read`'s `reconcile` the trader acknowledges.
#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct AckInput {
    pub revision: u64,
}

impl<H: Lend<Paper> + ?Sized> Call<H> for Ack {
    type Input = AckInput;
    type Answer = ReconcileReport;

    const SPEC: CallSpec = CallSpec::journaled(
        Spec {
            id: ACK_CAPABILITY_ID,
            module: TRADE_MODULE_ID,
            title: "Acknowledge the broker's mismatches",
            description: "Acknowledges the mismatches between the broker and the book that trade.account.read's reconcile showed at `revision`, and the new orders that got no clear answer and may be live, so entries go again: each mismatch is first journaled to the real-trades journal as an unattributed broker adjustment with both sides' numbers, then acked, and a position's re-bases the book's deal-booked net by the broker's difference. Own exposure on other symbols is reported only and needs no ack. Refused (route.reconcile_refused) when the revision moved; a mismatch also while the comparison is paused or when its row could not be journaled, and it then stays in the answer's `mismatches`. An order in doubt is cleared all the same, and a row that could not be journaled is said to the trader. A waiting exit whose position is not listed (`exit_unlisted`) ends unsent. A changed or new mismatch blocks again. Only the trader's own hand acknowledges (route.agent_cannot_ack_reconcile). Answers the reconcile report.",
            permissions: &[TRADE_PERMISSION_ID],
            stale_input_safety: Some("Acknowledging what is acknowledged journals nothing again."),
            posture: RETRYABLE,
            pagination: None,
        },
        EVENT_KIND,
    );

    fn run<A: JournalAccess>(
        input: AckInput,
        host: &mut H,
        cx: &mut CallCx<'_, A>,
    ) -> Result<ReconcileReport, ControlError> {
        let mut paper = host.lend();
        let route = paper.route_call().ok_or(Refusal::BrokerOff);
        let (mut route, actor) = (route.map_err(refusal_error)?, actor_of(cx.actor));
        (route.ack_reconcile(actor, input.revision)).map_err(refusal_error)?;
        Ok(route.reconcile())
    }
}

pub fn register<H: Lend<Paper> + ?Sized, A: JournalAccess>(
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
