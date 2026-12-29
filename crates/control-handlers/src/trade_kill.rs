//! `trade.kill.trip` and `trade.kill.clear`: the kill switch as named calls.
//!
//! The route session decides (`quantick_paper::route::BrokerSession::kill`);
//! this module names the actor, codes the refusal and journals the change.
//! `trade.account.read` reports the latches as its `kill` field.

use quantick_control::error::ControlError;
use quantick_control::registry::{IdempotencyPolicy::Optional, RegistryError};
use quantick_control_host::actions::ActionRegistry;
use quantick_control_host::authority::{Posture, Spec, TRADE_MODULE_ID};
use quantick_control_wire::command::{CommandId, Invoke};
use quantick_control_wire::readback::{Readback, TRADE_UNREACHABLE_TEST, journal};
use quantick_operability::{Mapping, Source, UiBehaviour};
use quantick_paper::route::{Actor, KillReport, Refusal};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::JournalAccess;
use crate::call::{Call, CallCx, CallSpec, dock_call};
use crate::lend::Lend;
use crate::trade::{Paper, PaperOwner, RETRYABLE, TRADE_PERMISSION_ID};
use crate::trade_account::{actor_of, refusal_error};

pub const TRIP_CAPABILITY_ID: &str = "trade.kill.trip";
pub const CLEAR_CAPABILITY_ID: &str = "trade.kill.clear";
pub const TRIPPED_EVENT_KIND: &str = "trade.kill.tripped";
pub const CLEARED_EVENT_KIND: &str = "trade.kill.cleared";

pub const TRIP_COMMAND: CommandId<KillInput> = CommandId::new(TRIP_CAPABILITY_ID);

/// The kill key.
#[must_use]
pub fn trip() -> Invoke {
    Invoke::new(TRIP_COMMAND, &KillInput {})
}

/// Both calls take nothing.
#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct KillInput {}

/// Trip (`on`) or clear the kill switch through the route session.
///
/// # Errors
///
/// The route's refusal, or `route.broker_off` where the host keeps none.
pub fn kill(paper: &mut dyn PaperOwner, on: bool, actor: Actor) -> Result<(), ControlError> {
    let route = paper.route_call().ok_or(Refusal::BrokerOff);
    route
        .and_then(|mut route| route.kill(on, actor))
        .map_err(refusal_error)
}

/// `trade.kill.trip` (`ON`) and `trade.kill.clear`.
pub struct Kill<const ON: bool>;

const TRIP_SPEC: Spec = Spec {
    id: TRIP_CAPABILITY_ID,
    module: TRADE_MODULE_ID,
    title: "Trip the kill switch",
    description: "Latches the kill switch on every venue that can hold exposure: every chart's simulator and the broker account wherever its route sits. Working orders are cancelled, positions closed at the market and entries refused until the trader clears it; every open chart's asset is locked on every route for the day. Any caller with the trade grant may trip it. Answers trade.account.read's kill.",
    permissions: &[TRADE_PERMISSION_ID],
    stale_input_safety: Some("Tripping a tripped switch latches what is latched again."),
    posture: Posture {
        risk_reducing: true,
        ..RETRYABLE
    },
    pagination: None,
};

impl<H: Lend<Paper> + ?Sized, const ON: bool> Call<H> for Kill<ON> {
    type Input = KillInput;
    type Answer = KillReport;

    const SPEC: CallSpec = if ON {
        CallSpec::journaled(TRIP_SPEC, TRIPPED_EVENT_KIND).untraced_by_hand()
    } else {
        CallSpec::journaled(
            Spec {
                id: CLEAR_CAPABILITY_ID,
                title: "Clear the kill switch",
                description: "Clears the kill switch once the broker's bridge says it is clear, or at once with no broker configured. Until then every venue stays latched, and kill.clear says whether the bridge refused, and why, or has not answered. The day's locks stay. Only the trader's own hand clears it (route.agent_cannot_clear_kill). Answers trade.account.read's kill.",
                stale_input_safety: Some("Clearing a clear switch changes nothing."),
                posture: RETRYABLE,
                ..TRIP_SPEC
            },
            CLEARED_EVENT_KIND,
        )
        .untraced_by_hand()
    };

    fn run<A: JournalAccess>(
        _input: KillInput,
        host: &mut H,
        cx: &mut CallCx<'_, A>,
    ) -> Result<KillReport, ControlError> {
        let mut paper = host.lend();
        kill(&mut *paper, ON, actor_of(cx.actor))?;
        let read = paper.account_route().ok_or(Refusal::BrokerOff);
        Ok(read.map_err(refusal_error)?.kill)
    }
}

/// Dock the family.
///
/// # Errors
///
/// A capability is already docked.
pub fn register<H, A>(registry: &mut ActionRegistry<H, A>) -> Result<(), RegistryError>
where
    H: Lend<Paper> + ?Sized,
    A: JournalAccess,
{
    dock_call::<Kill<true>, _, _>(registry)?;
    dock_call::<Kill<false>, _, _>(registry)
}

/// How a client reconciles an interrupted trip or clear.
pub const READBACKS: &[Readback] = &[
    journal(
        CLEAR_CAPABILITY_ID,
        Optional,
        CLEARED_EVENT_KIND,
        "payload.tripped",
        "an event after the pre-call cursor carries `tripped` false, or true while the broker is asked: then trade.account.read's kill says what became of it",
        &[TRADE_UNREACHABLE_TEST],
    ),
    journal(
        TRIP_CAPABILITY_ID,
        Optional,
        TRIPPED_EVENT_KIND,
        "payload.tripped",
        "an event after the pre-call cursor carries `tripped` true",
        &[TRADE_UNREACHABLE_TEST],
    ),
];

/// The UI behaviours these calls perform.
pub const BEHAVIOURS: &[UiBehaviour] = &[UiBehaviour {
    id: "trade.kill.trip",
    title: "Trip the kill switch: everything flat and latched, every asset locked for the day",
    keys: &[(Source::Hotkey, "PAPER_KILL_SHORTCUT")],
    mapping: Mapping::Capabilities(&["trade.kill.trip"]),
}];
