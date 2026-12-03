//! `trade.lock.read`: the trading lock as a named read, and its refusal as a
//! coded error; `trade.lock.mark.read` and `session.lock_mark.set`: its
//! price-axis marks, and how they draw.
//!
//! Every decision is the lock's (`quantick_paper::trading_lock`): the rules
//! in force, each route's day, what stands against an entry now and where
//! the marks stand. This module reads it through the active desk's account,
//! which shares the host's one lock, and turns a refused entry into
//! `control.permission_denied` naming the rule in `details.trading_lock`.
//! Nothing here changes the lock: editing the rules is the trader's alone,
//! and no call here can loosen one. The marks' display is a preference with
//! no trading side effect, so its set sits in the cockpit tier, like
//! `session.pnl_display.set`, and persists through the same fan-out a
//! menu pick does.
//!
//! Both reads ask only for `observe`: an exception the observer threat model
//! names (`docs/control-plane/observer-threat-model.md`, section 7).

use quantick_control::error::{ControlError, codes};
use quantick_control::registry::IdempotencyPolicy;
use quantick_control::registry::RegistryError;
use quantick_control_host::actions::{ActionRegistry, ReplayTrace};
use quantick_control_host::admission::known_error;
use quantick_control_host::authority::{COCKPIT_PERMISSIONS, DURABLE, READ, Spec, TRADE_MODULE_ID};
use quantick_control_host::journal::NewEvent;
use quantick_paper::trading_lock::{LockMarks, LockRefusal, LockReport, MarkDisplay};
use quantick_session::paper::SharedChange;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::JournalAccess;
use crate::call::{Call, CallCx, CallSpec, dock_call};
use crate::trade::{PaperHost, TradeDesk, no_chart_open};
use crate::wire::readback::{EVERY_OPTIONAL_TEST, Readback, journal};

pub const READ_CAPABILITY_ID: &str = "trade.lock.read";
pub const MARK_READ_CAPABILITY_ID: &str = "trade.lock.mark.read";
pub const MARK_SET_CAPABILITY_ID: &str = "session.lock_mark.set";
/// What a set journals.
pub const MARK_EVENT_KIND: &str = "session.lock_mark.changed";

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

/// Read where the lock's price-axis marks stand and how they draw.
#[derive(Clone, Copy, Debug)]
pub struct LockMarkRead;

/// How the lock's marks draw; each choice left out stays as it is.
#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SetLockMarkInput {
    /// The lock mark as a dashed line across the pane (`true`) or a tick
    /// at the price axis's edge (`false`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lock_dashed: Option<bool>,
    /// Show the break-even mark.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub break_even: Option<bool>,
    /// The break-even mark as a dashed line (`true`) or a tick (`false`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub break_even_dashed: Option<bool>,
}

/// The marks on the active chart and how they draw.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, JsonSchema)]
pub struct LockMarkView {
    /// How the trader wants the marks drawn, the same on every chart.
    pub display: MarkDisplay,
    /// Where they stand on the active chart's route; absent while none
    /// does: no lock, the daily-loss rule off, or flat with no price or
    /// ticket quantity yet, or flat on a locked day.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub marks: Option<LockMarks>,
}

fn mark_view(desk: &dyn TradeDesk) -> LockMarkView {
    LockMarkView {
        display: desk.account().lock_mark(),
        marks: desk.lock_marks(),
    }
}

impl<H: PaperHost + ?Sized> Call<H> for LockMarkRead {
    type Input = LockReadInput;
    type Answer = LockMarkView;

    const SPEC: CallSpec = CallSpec {
        spec: Spec {
            id: MARK_READ_CAPABILITY_ID,
            module: TRADE_MODULE_ID,
            title: "Read the trading lock's price-axis marks",
            description: "Reads where the day-lock and break-even marks stand on the active chart and how they are drawn. The lock price is where closing the open position would bring the day's counted loss to the daily limit; the break-even price is where closing it would bring the day's result back to zero. With a position open there is one side, from its average entry and size; flat there are two, a long and a short, for an entry of the ticket's quantity at the last price. Answers the route, the reference price, the quantity, the limit and the day's result in points times contracts, whether the day is locked already (then no lock price stands), and the display: each mark as a tick or a dashed line, and whether break-even is shown. Absent marks mean the daily-loss rule is off or nothing to measure from yet. Changes nothing.",
            permissions: &["observe"],
            stale_input_safety: None,
            posture: READ,
            pagination: None,
        },
        event: None,
        replay: ReplayTrace::Recorded,
    };

    fn run<A: JournalAccess>(
        _input: LockReadInput,
        host: &mut H,
        _cx: &mut CallCx<'_, A>,
    ) -> Result<LockMarkView, ControlError> {
        let owner = host.paper();
        Ok(mark_view(owner.active_desk().ok_or_else(no_chart_open)?))
    }
}

impl<H: PaperHost + ?Sized> Call<H> for SetLockMarkInput {
    type Input = Self;
    type Answer = LockMarkView;

    const SPEC: CallSpec = CallSpec {
        spec: Spec {
            id: MARK_SET_CAPABILITY_ID,
            module: crate::wire::session::MODULE_ID,
            title: "Set how the trading lock's marks draw",
            description: "Sets how the day-lock and break-even marks draw on the price axis of every chart: each as a small tick at the axis edge or as a dashed line across the pane with its tag, and whether the break-even mark is shown. A choice left out stays as it is; an empty call only reads. The choice is remembered across restarts, the same as the price axis menu's day-lock section. A display preference: it changes no rule, order, position or stored trade. Answers what `trade.lock.mark.read` does.",
            permissions: COCKPIT_PERMISSIONS,
            stale_input_safety: Some(
                "The call names the state it wants rather than toggling it; repeating it leaves the same display and answers it.",
            ),
            posture: DURABLE,
            pagination: None,
        },
        event: None,
        replay: ReplayTrace::Excluded,
    };

    fn run<A: JournalAccess>(
        input: Self,
        host: &mut H,
        cx: &mut CallCx<'_, A>,
    ) -> Result<LockMarkView, ControlError> {
        let mut owner = host.paper();
        let paper = &mut *owner;
        let account = paper
            .active_desk_mut()
            .ok_or_else(no_chart_open)?
            .account_mut();
        let was = account.lock_mark();
        let display = MarkDisplay {
            lock_dashed: input.lock_dashed.unwrap_or(was.lock_dashed),
            break_even: input.break_even.unwrap_or(was.break_even),
            break_even_dashed: input.break_even_dashed.unwrap_or(was.break_even_dashed),
        };
        if display != was {
            account.set_lock_mark(display);
            paper.persist(SharedChange::LockMark);
            // Journaled only when the display moved, and without the marks:
            // the event says what changed, not where the position stands.
            let payload = json!({ "asked": input, "display": display });
            cx.access.record_event(NewEvent::by(
                crate::wire::session::MODULE_ID,
                MARK_EVENT_KIND,
                cx.actor,
                payload,
            ));
        }
        Ok(mark_view(paper.active_desk().ok_or_else(no_chart_open)?))
    }
}

/// How a client reconciles an interrupted set.
pub const READBACKS: &[Readback] = &[journal(
    MARK_SET_CAPABILITY_ID,
    IdempotencyPolicy::Optional,
    MARK_EVENT_KIND,
    "payload.display.lock_dashed, payload.display.break_even, payload.display.break_even_dashed",
    "an event after the pre-call cursor carries the display asked for",
    &[EVERY_OPTIONAL_TEST],
)];

/// Dock the reads and the display set beside the trade calls.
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
    dock_call::<LockMarkRead, _, _>(registry)?;
    dock_call::<SetLockMarkInput, _, _>(registry)
}

#[cfg(test)]
#[path = "trade_lock_tests.rs"]
mod trade_lock_tests;
