//! `trade.lock.read`: the trading lock as a named read, and its refusal as a
//! coded error.
//!
//! Every decision is the lock's (`quantick_paper::trading_lock`): the rules
//! in force, each route's day and what stands against an entry now. This
//! module reads it through the active desk's account, which shares the
//! host's one lock, and turns a refused entry into `control.permission_denied`
//! naming the rule in `details.trading_lock`. It changes nothing: editing
//! the rules is the trader's alone, and no call here can loosen one.

use quantick_control::error::{ControlError, codes};
use quantick_control::registry::RegistryError;
use quantick_control_host::actions::{ActionRegistry, ReplayTrace};
use quantick_control_host::admission::known_error;
use quantick_control_host::authority::{READ, Spec, TRADE_MODULE_ID};
use quantick_paper::trading_lock::{LockRefusal, LockReport};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::JournalAccess;
use crate::call::{Call, CallCx, CallSpec, dock_call};
use crate::trade::{PaperHost, no_chart_open};

pub const READ_CAPABILITY_ID: &str = "trade.lock.read";

/// Reads take nothing.
#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct LockReadInput {}

/// An entry the trading lock refused: the rule and the number in the
/// message, the rule's id in `details.trading_lock`. Nothing was sent.
#[must_use]
pub fn locked_error(refusal: &LockRefusal) -> ControlError {
    let mut error = known_error(codes::PERMISSION_DENIED, &refusal.sentence, false);
    error.context.details = Some(json!({ "trading_lock": refusal.rule.id() }));
    error.context.next_steps = vec![format!(
        "call {READ_CAPABILITY_ID} to see what stands and until when"
    )];
    error
}

impl<H: PaperHost + ?Sized> Call<H> for LockReadInput {
    type Input = Self;
    type Answer = LockReport;

    const SPEC: CallSpec = CallSpec {
        spec: Spec {
            id: READ_CAPABILITY_ID,
            module: TRADE_MODULE_ID,
            title: "Read the trading lock",
            description: "Reads the trader's day discipline: the rules in force today and their mode (refuse or warn), the rules the next session date starts with when they were changed, and for SIM, DEMO and REAL the day's result in points, the loss the daily limit counts, the budget left, the size an entry may leave now, the pause left, and whether entries are locked and why. Changes nothing.",
            permissions: &["observe", "observe.paper"],
            stale_input_safety: None,
            posture: READ,
            pagination: None,
        },
        event: None,
        replay: ReplayTrace::Recorded,
    };

    fn run<A: JournalAccess>(
        _input: Self,
        host: &mut H,
        _cx: &mut CallCx<'_, A>,
    ) -> Result<LockReport, ControlError> {
        let owner = host.paper();
        let desk = owner.active_desk().ok_or_else(no_chart_open)?;
        let lock = desk.account().trading_lock().ok_or_else(|| {
            known_error(
                codes::CAPABILITY_UNAVAILABLE,
                "this window keeps no trading lock",
                false,
            )
        })?;
        Ok(lock.report())
    }
}

/// Dock the read beside the trade calls.
///
/// # Errors
///
/// The capability is already docked.
pub fn register<H, A>(registry: &mut ActionRegistry<H, A>) -> Result<(), RegistryError>
where
    H: PaperHost + ?Sized,
    A: JournalAccess,
{
    dock_call::<LockReadInput, _, _>(registry)
}

#[cfg(test)]
#[path = "trade_lock_tests.rs"]
mod trade_lock_tests;
