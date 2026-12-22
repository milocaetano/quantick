//! `trade.position.close`, `trade.position.protect` and
//! `trade.order.cancel_all`: the position card's Close and Close 50%, its
//! stop and target edits and Breakeven, and Cancel all orders, as named calls.
//!
//! Each input states the [`TradeCommand`] the card's press sends
//! (`quantick_session::paper`'s wire), and the active desk runs it through
//! `TabPaper::execute` like every other surface: a close and a cancel-all
//! open nothing, so neither the trading lock nor a chart out of sync with
//! its feed holds them; a protect whose stop loosens is judged by
//! the lock's stop rules in the account, and its refusal comes back coded
//! with the rule (`crate::trade_lock::locked_error`). Break-even's in-profit
//! gate is the desk's (`quantick_paper::desk::PositionActions`). What is here
//! is the docking, the refusals' codes and the journal; the family's posture
//! and permission are `crate::trade`'s.

use quantick_control::envelope::ActorContext;
use quantick_control::error::{ControlError, codes};
use quantick_control::registry::IdempotencyPolicy::Forbidden;
use quantick_control::registry::RegistryError;
use quantick_control_host::actions::ActionRegistry;
use quantick_control_host::admission::known_error;
use quantick_control_host::authority::{Spec, TRADE_MODULE_ID, TRADE_PERMISSION_ID};
use quantick_operability::{Mapping, Source, UiBehaviour};
use quantick_paper::PaperAccount;
use quantick_session::paper::{
    CANCEL_ALL_EVENT_KIND, CLOSE_EVENT_KIND, CancelAllInput, ClosePositionInput,
    PROTECT_EVENT_KIND, ProtectInput, TradeCommand, TradeRefusal, TradeResult,
};
use serde_json::{Value, json};

use crate::JournalAccess;
use crate::call::{Call, CallCx, CallSpec, dock_call};
use crate::lend::Lend;
use crate::trade::{Paper, PaperOwner, RISK_REDUCING, TRADE, no_chart_open};
use quantick_control_wire::command::{CommandId, Invoke};
use quantick_control_wire::readback::{Readback, TRADE_UNREACHABLE_TEST, snapshot};
use quantick_control_wire::session::PAPER_SCOPE_ID;

pub const CLOSE_CAPABILITY_ID: &str = "trade.position.close";

pub const PROTECT_CAPABILITY_ID: &str = "trade.position.protect";

pub const CANCEL_ALL_CAPABILITY_ID: &str = "trade.order.cancel_all";

pub const CLOSE_COMMAND: CommandId<ClosePositionInput> = CommandId::new(CLOSE_CAPABILITY_ID);
pub const CANCEL_ALL_COMMAND: CommandId<CancelAllInput> = CommandId::new(CANCEL_ALL_CAPABILITY_ID);

/// Shift+X.
#[must_use]
pub fn cancel_all() -> Invoke {
    Invoke::new(CANCEL_ALL_COMMAND, &CancelAllInput {})
}

/// Run the command `state` reads off the active desk's account, refusing
/// what the tab refused, and answer what the desk shows after it.
fn run<E: ToString>(
    paper: &mut dyn PaperOwner,
    actor: &ActorContext,
    state: impl FnOnce(&PaperAccount) -> Result<TradeCommand, E>,
) -> Result<TradeResult, ControlError> {
    // A broker order from anyone but the trader's hand is the config's to
    // allow, an exit included: the route's rule, not this family's.
    crate::trade_account::write_allowed(paper, actor)?;
    let desk = paper.active_desk_mut().ok_or_else(no_chart_open)?;
    let command = state(desk.account()).map_err(crate::invalid)?;
    let outcome = desk.execute_as(command, crate::trade_account::origin_of(actor));
    if let Some(refusal) = outcome.refusal {
        return Err(match refusal {
            TradeRefusal::Ticket(sentence) => ControlError::invalid_request(sentence),
            TradeRefusal::Locked(refusal) => crate::trade_lock::locked_error(&refusal),
            // None of these grows exposure, so the desync gate never holds
            // one; answered all the same rather than assumed away.
            TradeRefusal::Paused(gate) => {
                known_error(codes::CAPABILITY_UNAVAILABLE, gate.sentence(), true)
            }
        });
    }
    Ok(TradeResult::of(
        desk.account(),
        desk.ruler_ticks(),
        &outcome.events,
    ))
}

/// The journal payload: what was asked, what the venue answered and the
/// position it left, so a reviewer reads who moved a stop and where to.
fn entry(asked: Value, answer: &Value) -> Value {
    json!({
        "asked": asked,
        "accepted": answer["accepted"],
        "rejected_because": answer["rejected_because"],
        "position": answer["position"],
        "simulated": true,
    })
}

/// Close one position, over [`ClosePositionInput`]: a local marker, since the wire
/// input's crate is not this one (the orphan rule; the marker keeps a `Call` move legal).
pub struct ClosePosition;

impl<H: Lend<Paper> + ?Sized> Call<H> for ClosePosition {
    type Input = ClosePositionInput;
    type Answer = TradeResult;

    const SPEC: CallSpec = CallSpec::journaled(
        Spec {
            id: CLOSE_CAPABILITY_ID,
            module: TRADE_MODULE_ID,
            title: "Close the simulated position, or part of it",
            description: "Exits the open position at the next print, or at most `quantity` of it - the position card's Close and Close 50%. It never reverses, and the part left keeps its average entry and protection. Risk-reducing: neither the trading lock nor a chart out of sync with its feed holds it.",
            permissions: &[TRADE_PERMISSION_ID],
            stale_input_safety: Some(
                "The position closed is the account's when the call lands; a quantity over it closes it all and never opens the other side. Not safe to retry with a quantity: a second call closes that much again.",
            ),
            posture: RISK_REDUCING,
            pagination: None,
        },
        CLOSE_EVENT_KIND,
    )
    .untraced_by_hand();

    fn run<A: JournalAccess>(
        input: ClosePositionInput,
        host: &mut H,
        cx: &mut CallCx<'_, A>,
    ) -> Result<TradeResult, ControlError> {
        run(&mut *host.lend(), cx.actor, |_| {
            TradeCommand::try_from(input)
        })
    }

    fn entry(asked: Value, answer: &Value) -> Value {
        entry(asked, answer)
    }
}

/// Protect one position, over [`ProtectInput`]: a local marker, since the wire
/// input's crate is not this one (the orphan rule; the marker keeps a `Call` move legal).
pub struct ProtectPosition;

impl<H: Lend<Paper> + ?Sized> Call<H> for ProtectPosition {
    type Input = ProtectInput;
    type Answer = TradeResult;

    const SPEC: CallSpec = CallSpec::journaled(
        Spec {
            id: PROTECT_CAPABILITY_ID,
            module: TRADE_MODULE_ID,
            title: "Set the simulated position's stop and target",
            description: "Moves the open position's protective stop and profit target, one leg or both: a decimal string sets a leg, null removes it, a leg left out stays. Under a ladder (`position.laddered`) no leg can stay, so both are named and replace the rungs with one stop and target. `breakeven` puts the stop at the average entry, as the position card's Breakeven does, and is refused unless the position is in profit at the last print. A stop removed or moved farther from the entry is judged by the trading lock's stop rules and refused with the rule; a tighter stop and a target never are.",
            permissions: &[TRADE_PERMISSION_ID],
            stale_input_safety: Some(
                "Levels are absolute prices, judged against the position the account holds when the call lands: a stop the market has already passed is refused in the venue's words, and a leg left out keeps the level it has then, not one the caller read earlier.",
            ),
            posture: TRADE,
            pagination: None,
        },
        PROTECT_EVENT_KIND,
    );

    fn run<A: JournalAccess>(
        input: ProtectInput,
        host: &mut H,
        cx: &mut CallCx<'_, A>,
    ) -> Result<TradeResult, ControlError> {
        run(&mut *host.lend(), cx.actor, |account| {
            TradeCommand::try_from((input, account))
        })
    }

    fn entry(asked: Value, answer: &Value) -> Value {
        entry(asked, answer)
    }
}

/// Cancel every working order, over [`CancelAllInput`]: a local marker, since the wire
/// input's crate is not this one (the orphan rule; the marker keeps a `Call` move legal).
pub struct CancelAllOrders;

impl<H: Lend<Paper> + ?Sized> Call<H> for CancelAllOrders {
    type Input = CancelAllInput;
    type Answer = TradeResult;

    const SPEC: CallSpec = CallSpec::journaled(
        Spec {
            id: CANCEL_ALL_CAPABILITY_ID,
            module: TRADE_MODULE_ID,
            title: "Cancel every working order",
            description: "Removes every working order without trading - resting orders and entries still in flight to the venue - as the Trading panel's Cancel all orders and Shift+X do. A position's single stop and target stay, but a laddered position's rungs are working orders and go with the rest, leaving it unprotected: read `position.laddered` first. Neither the trading lock nor a chart out of sync with its feed holds it.",
            permissions: &[TRADE_PERMISSION_ID],
            stale_input_safety: Some(
                "Names no order: it cancels whatever is working when it lands, an order placed after the caller's last read included.",
            ),
            // Not risk-reducing: under a ladder it cancels the rungs that
            // protect the position.
            posture: TRADE,
            pagination: None,
        },
        CANCEL_ALL_EVENT_KIND,
    )
    .untraced_by_hand();

    fn run<A: JournalAccess>(
        input: CancelAllInput,
        host: &mut H,
        cx: &mut CallCx<'_, A>,
    ) -> Result<TradeResult, ControlError> {
        run(&mut *host.lend(), cx.actor, |_| {
            TradeCommand::try_from(input)
        })
    }

    fn entry(asked: Value, answer: &Value) -> Value {
        entry(asked, answer)
    }
}

/// Dock the family: one row in the manifest, nothing else opens.
pub fn register<H, A>(registry: &mut ActionRegistry<H, A>) -> Result<(), RegistryError>
where
    H: Lend<Paper> + ?Sized,
    A: JournalAccess,
{
    dock_call::<ClosePosition, _, _>(registry)?;
    dock_call::<ProtectPosition, _, _>(registry)?;
    dock_call::<CancelAllOrders, _, _>(registry)
}

/// How a client reconciles an interrupted position call: from the paper
/// scope, after the next print for a close.
pub const READBACKS: &[Readback] = &[
    snapshot(
        "trade.order.cancel_all",
        Forbidden,
        PAPER_SCOPE_ID,
        "tabs[].working_order_count",
        "`working_order_count` is zero, or counts only orders placed after the call",
        &[TRADE_UNREACHABLE_TEST],
    ),
    snapshot(
        "trade.position.close",
        Forbidden,
        PAPER_SCOPE_ID,
        "tabs[].position.quantity",
        "after the next print the position is smaller than the pre-call reading by the quantity asked, or gone",
        &[TRADE_UNREACHABLE_TEST],
    ),
    snapshot(
        "trade.position.protect",
        Forbidden,
        PAPER_SCOPE_ID,
        "tabs[].position.stop_loss, tabs[].position.take_profit, tabs[].position.laddered",
        "the position carries the stop and target asked for, and a ladder it had is gone",
        &[TRADE_UNREACHABLE_TEST],
    ),
];

/// The UI behaviours these calls perform, joined into the matrix by the manifest row.
pub const BEHAVIOURS: &[UiBehaviour] = &[
    UiBehaviour {
        id: "trade.orders.cancel_all",
        title: "Cancel every working order without trading",
        reach: "Trading panel, Shift+X",
        keys: &[(Source::Hotkey, "PAPER_CANCEL_SHORTCUT")],
        mapping: Mapping::Capabilities(&["trade.order.cancel_all"]),
    },
    UiBehaviour {
        id: "trade.position.breakeven",
        title: "Move the position's stop to its entry while in profit",
        reach: "the Trading panel's position card",
        keys: &[(Source::Authored, "the position card Breakeven button")],
        mapping: Mapping::Capabilities(&["trade.position.protect"]),
    },
    UiBehaviour {
        id: "trade.position.bracket",
        title: "Set or remove the open position's stop and target",
        reach: "the Trading panel's position card SL and TP rows",
        keys: &[(
            Source::Authored,
            "the position card SL and TP rows, their Set and clear buttons",
        )],
        mapping: Mapping::Capabilities(&["trade.position.protect"]),
    },
    UiBehaviour {
        id: "trade.position.close",
        title: "Exit the open position at the next print",
        reach: "toolbar trade group, Trading panel",
        keys: &[(Source::ToolbarAction, "PaperClose")],
        mapping: Mapping::Capabilities(&["trade.position.close"]),
    },
    UiBehaviour {
        id: "trade.position.close_half",
        title: "Close half the open position at the next print",
        reach: "the Trading panel's position card",
        keys: &[(Source::Authored, "the position card Close 50% button")],
        mapping: Mapping::Capabilities(&["trade.position.close"]),
    },
];

#[cfg(test)]
#[path = "trade_position_tests.rs"]
mod trade_position_tests;
