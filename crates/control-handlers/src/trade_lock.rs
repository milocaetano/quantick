//! `trade.lock.read` and `trade.lock.set`: the trading lock as a named read
//! and the trader's edit of its rules, and its refusal as a coded error.
//!
//! Every decision is the lock's (`quantick_paper::trading_lock`): the rules
//! in force, each route's day, what stands against an entry now, and that
//! an edit only changes the rules the next session date starts with. This
//! module reaches it through the active desk's account, which shares the
//! host's one lock, and turns a refused entry into `control.permission_denied`
//! naming the rule in `details.trading_lock`. The edit asks for the `trade`
//! grant, the trader's alone: an observer or an analyst is refused before
//! dispatch, and no call here changes today's rules.

use quantick_control::error::{ControlError, codes};
use quantick_control::registry::IdempotencyPolicy::Optional;
use quantick_control::registry::{EffectPersistence, IdempotencyPolicy, RegistryError};
use quantick_control_host::actions::{ActionRegistry, ReplayTrace};
use quantick_control_host::admission::known_error;
use quantick_control_host::authority::{Posture, READ, Spec, TRADE_MODULE_ID, TRADE_PERMISSION_ID};
use quantick_paper::trading_lock::{LockHandle, LockRefusal, LockReport, LockRules, Preset};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::JournalAccess;
use crate::call::{Call, CallCx, CallSpec, dock_call};
use crate::trade::{PaperHost, TRADE, no_chart_open};
use crate::wire::readback::{Readback, TRADE_UNREACHABLE_TEST, journal};

pub const READ_CAPABILITY_ID: &str = "trade.lock.read";
pub const SET_CAPABILITY_ID: &str = "trade.lock.set";
/// What an edit journals under, with the caller's input as `asked`.
pub const CHANGED_EVENT_KIND: &str = "trade.lock.changed";

/// An edit saves the rules wanted, and the same rules twice leave the same
/// rules, so a dropped call may be retried.
const EDIT: Posture = Posture {
    persistence: EffectPersistence::Durable,
    idempotency: IdempotencyPolicy::Optional,
    ..TRADE
};

/// How a client reconciles an edit whose answer it never saw.
pub const READBACKS: &[Readback] = &[journal(
    SET_CAPABILITY_ID,
    Optional,
    CHANGED_EVENT_KIND,
    "payload.asked",
    "an event after the pre-call cursor carries the caller's input as `asked`",
    &[TRADE_UNREACHABLE_TEST],
)];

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

/// The trader's edit: a preset, or the whole set of rules. Exactly one.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct LockSetInput {
    /// A named set of the four rules; the mode wanted stays as it is.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub preset: Option<Preset>,
    /// Every rule, its switch and its number, and the mode; a part left out
    /// reads as off (a rule) or `refuse` (the mode), so send the whole set.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rules: Option<LockRules>,
}

/// The lock the active desk's account answers to.
fn active_lock<H: PaperHost + ?Sized>(host: &mut H) -> Result<LockHandle, ControlError> {
    let owner = host.paper();
    let desk = owner.active_desk().ok_or_else(no_chart_open)?;
    desk.account().trading_lock().cloned().ok_or_else(|| {
        known_error(
            codes::CAPABILITY_UNAVAILABLE,
            "this window keeps no trading lock",
            false,
        )
    })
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
            permissions: &["observe"],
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
        Ok(active_lock(host)?.report())
    }
}

impl<H: PaperHost + ?Sized> Call<H> for LockSetInput {
    type Input = Self;
    type Answer = LockReport;

    const SPEC: CallSpec = CallSpec {
        spec: Spec {
            id: SET_CAPABILITY_ID,
            module: TRADE_MODULE_ID,
            title: "Edit the trading lock's rules",
            description: "Sets the trader's day discipline from a preset (off, light, standard, strict; the mode stays) or from the whole set of rules. The edit takes effect at the next session date: today's rules never change, so loosening never unlocks today. Answers the lock as trade.lock.read does, the edited rules under next_rules. Only the trader's own grant reaches it.",
            permissions: &[TRADE_PERMISSION_ID],
            stale_input_safety: Some(
                "The call states the whole outcome: the rules it names replace the rules wanted, whatever they were, and today's rules are never touched.",
            ),
            posture: EDIT,
            pagination: None,
        },
        event: Some(CHANGED_EVENT_KIND),
        replay: ReplayTrace::Recorded,
    };

    fn run<A: JournalAccess>(
        input: Self,
        host: &mut H,
        _cx: &mut CallCx<'_, A>,
    ) -> Result<LockReport, ControlError> {
        let lock = active_lock(host)?;
        let report = lock.report();
        let rules = match (input.preset, input.rules) {
            (Some(preset), None) => preset.rules(report.wanted().mode),
            (None, Some(rules)) => rules,
            _ => {
                return Err(ControlError::invalid_request(
                    "name exactly one of preset and rules",
                ));
            }
        };
        lock.set_rules(rules)
            .map_err(ControlError::invalid_request)?;
        Ok(lock.report())
    }

    fn entry(asked: Value, answer: &Value) -> Value {
        json!({ "asked": asked, "next_rules": answer["next_rules"] })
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
    dock_call::<LockReadInput, _, _>(registry)?;
    dock_call::<LockSetInput, _, _>(registry)
}

#[cfg(test)]
#[path = "trade_lock_tests.rs"]
mod trade_lock_tests;
