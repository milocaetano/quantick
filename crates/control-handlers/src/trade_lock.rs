//! `trade.lock.read` and `trade.lock.set`: the trading lock as a named read
//! and the trader's edit of its rules, and its refusal as a coded error;
//! `trade.lock.restore_last_good`: the last rules that read, put back while
//! the rules file does not;
//! `trade.lock.lock_now`: the trader's own lock of a route and asset for
//! the rest of the day;
//! `trade.lock.mark.read` and `session.lock_mark.set`: its price-axis marks,
//! and how they draw.
//!
//! Every decision is the lock's (`quantick_paper::trading_lock`): the rules
//! in force, each route's day, what stands against an entry now, where the
//! marks stand, and that an edit only changes the rules the next session
//! date starts with. This module reads it through the active desk's account,
//! which shares the host's one lock, and turns a refused entry into
//! `control.permission_denied` naming the rule in `details.trading_lock`.
//! The edit asks for the `trade` grant, the trader's alone: an observer or an
//! analyst is refused before dispatch, and an agent's set that loosens
//! today's rules waits for the next session date. The marks' display is a
//! preference with no trading side effect, so its set sits in the cockpit
//! tier, like `session.pnl_display.set`, and persists through the same
//! fan-out a menu pick does.
//!
//! Both reads ask only for `observe`: an exception the observer threat model
//! names (`docs/control-plane/observer-threat-model.md`, section 7).

use quantick_control::error::{ControlError, codes};
use quantick_control::registry::{EffectPersistence, IdempotencyPolicy, RegistryError};
use quantick_control_host::actions::{ActionRegistry, ReplayTrace};
use quantick_control_host::admission::known_error;
use quantick_control_host::authority::{
    COCKPIT_PERMISSIONS, DURABLE, Posture, READ, Spec, TRADE_MODULE_ID, TRADE_PERMISSION_ID,
};
use quantick_control_host::journal::NewEvent;
use quantick_operability::{Mapping, Source, UiBehaviour};
use quantick_paper::trading_lock::{
    LockHandle, LockMarks, LockRefusal, LockReport, LockRules, MarkDisplay, Preset, ROUTES,
    RouteAsset,
};
use quantick_session::paper::SharedChange;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::JournalAccess;
use crate::call::{Call, CallCx, CallSpec, dock_call};
use crate::invalid;
use crate::trade::{PaperHost, TRADE, TradeDesk, no_chart_open};
use quantick_control_wire::readback::{
    EVERY_OPTIONAL_TEST, Expect, Readback, TRADE_UNREACHABLE_TEST, journal,
};

pub const READ_CAPABILITY_ID: &str = "trade.lock.read";
pub const SET_CAPABILITY_ID: &str = "trade.lock.set";
pub const RESTORE_CAPABILITY_ID: &str = "trade.lock.restore_last_good";
pub const LOCK_NOW_CAPABILITY_ID: &str = "trade.lock.lock_now";
pub const MARK_READ_CAPABILITY_ID: &str = "trade.lock.mark.read";
pub const MARK_SET_CAPABILITY_ID: &str = "session.lock_mark.set";
/// What an edit journals under, with the caller's input as `asked`.
pub const CHANGED_EVENT_KIND: &str = "trade.lock.changed";
/// What a restore journals, with the caller's input as `asked`.
pub const RESTORED_EVENT_KIND: &str = "trade.lock.restored";
/// What a lock now journals, with the caller's input as `asked`.
pub const LOCKED_EVENT_KIND: &str = "trade.lock.locked";
/// What a mark display set journals.
pub const MARK_EVENT_KIND: &str = "session.lock_mark.changed";

/// An edit saves the rules wanted, and the same rules twice leave the same
/// rules, so a dropped call may be retried.
const EDIT: Posture = Posture {
    persistence: EffectPersistence::Durable,
    idempotency: IdempotencyPolicy::Optional,
    ..TRADE
};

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
    /// A named set of the rules; the mode wanted stays as it is.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub preset: Option<Preset>,
    /// Every rule, its switch and its numbers, and the mode; a part left out
    /// reads as its default — a rule off, except the auto-flatten, which is
    /// on and acts only with the daily limit on; a number at its shipped
    /// value; the mode `refuse` — so send the whole set.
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
            description: "Reads the trader's day discipline: the rules in force today and their mode (refuse or warn), the rules the next session date starts with when they were changed, and for SIM, DEMO and REAL the day's result in points, the open positions' result, the loss the daily limit counts with them, the budget left, the size an entry may leave now (an entry over it is trimmed to it), the pause left, the loss at which the auto-flatten fires and whether it fired, whether entries are locked and why, and when an edit made now would take effect (today while the day has no activity and no position is held, else the next session; an agent's loosening waits for the next session whatever it says), and whether the trader's rules file read: while rules_file is unreadable every rule is off (from the next session when a day saved before the file broke still stands under its rules, as rules says), and it names the file, the reason and whether the last rules that read can be put back (trade.lock.restore_last_good). Changes nothing.",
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
            description: "Sets the trader's day discipline from a preset (the mode and each asset's own rules stay) or the whole rules; an assets section replaces them for that asset (enabled false frees it). While today has no activity (no close, fired auto-flatten or losing run) and no position is held, the edit takes effect today; otherwise at the next session date, so loosening never unlocks today. An agent's set that loosens any rule for any asset waits for the next session date even on a quiet day, and before any date is told is refused. Answers as trade.lock.read does; edit_takes_effect says which date, and an edit that waits shows under next_rules. Trader's grant only.",
            permissions: &[TRADE_PERMISSION_ID],
            stale_input_safety: Some(
                "The rules it names replace the rules wanted, whatever they were; edit_takes_effect says whether today's changed too.",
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
        cx: &mut CallCx<'_, A>,
    ) -> Result<LockReport, ControlError> {
        let lock = active_lock(host)?;
        let report = lock.report();
        let rules = match (input.preset, input.rules) {
            // A preset sets the rules every asset shares; the assets' own
            // stay. An agent's waiting mode is never a preset's.
            (Some(preset), None) => LockRules {
                assets: report.wanted().assets.clone(),
                ..preset.rules(if lock.agent_loosening_waits() {
                    report.rules.mode
                } else {
                    report.wanted().mode
                })
            },
            (None, Some(rules)) => rules,
            _ => {
                return Err(ControlError::invalid_request(
                    "name exactly one of preset and rules",
                ));
            }
        };
        lock.set_rules_by(rules, crate::trade_account::actor_of(cx.actor))
            .map_err(invalid)?;
        Ok(lock.edit_report())
    }

    fn entry(asked: Value, answer: &Value) -> Value {
        json!({
            "asked": asked,
            "edit_takes_effect": answer["edit_takes_effect"],
            "next_rules": answer["next_rules"],
        })
    }
}

/// Put back the last rules that read; takes nothing.
#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct LockRestoreInput {}

impl<H: PaperHost + ?Sized> Call<H> for LockRestoreInput {
    type Input = Self;
    type Answer = LockReport;

    const SPEC: CallSpec = CallSpec {
        spec: Spec {
            id: RESTORE_CAPABILITY_ID,
            module: TRADE_MODULE_ID,
            title: "Restore the trading lock's last rules",
            description: "While trade.lock.read says rules_file is unreadable (every rule off, or from the next session while a saved day still stands) and last_good is true, puts back the last rules the trader's file held when it read: they become the rules wanted and, like any set by the same actor, today's while the day is quiet; and today's even after activity while no position is open, unless that would loosen rules today already stands under. The unreadable file is kept aside as trading-lock.unreadable-<ms>.toml before the rules are written back. The rules are the trader's own, so an agent's call takes effect like his. Refused while the file reads or no copy is kept; nothing changes then. Answers the lock as trade.lock.read does.",
            permissions: &[TRADE_PERMISSION_ID],
            stale_input_safety: Some(
                "The call names no rules: it puts back only the copy kept, and only while the rules file does not read; a repeat after it took effect is refused and changes nothing.",
            ),
            posture: EDIT,
            pagination: None,
        },
        event: Some(RESTORED_EVENT_KIND),
        replay: ReplayTrace::Recorded,
    };

    fn run<A: JournalAccess>(
        _input: Self,
        host: &mut H,
        cx: &mut CallCx<'_, A>,
    ) -> Result<LockReport, ControlError> {
        let lock = active_lock(host)?;
        lock.restore_last_good(crate::trade_account::actor_of(cx.actor))
            .map_err(invalid)?;
        Ok(lock.edit_report())
    }

    fn entry(asked: Value, answer: &Value) -> Value {
        json!({ "asked": asked, "rules": answer["rules"] })
    }
}

/// Lock entries on a route and asset for the rest of the session date.
#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct LockNowInput {
    /// `sim`, `demo` or `real`; the active chart's route when left out.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub route: Option<String>,
    /// The asset as trade.lock.read names it (`WIN`); the active chart's
    /// when left out.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub asset: Option<String>,
}

impl<H: PaperHost + ?Sized> Call<H> for LockNowInput {
    type Input = Self;
    type Answer = LockReport;

    const SPEC: CallSpec = CallSpec {
        spec: Spec {
            id: LOCK_NOW_CAPABILITY_ID,
            module: TRADE_MODULE_ID,
            title: "Lock a route and asset for the rest of the day",
            description: "The trader's own lock: from now until the next session date every entry that opens or grows a position on that route and asset is refused, in warn mode too; closes, reductions and cancels still go, and other assets and routes are untouched. It is kept with the day, so a restart keeps it, and nothing lifts it before the next session date, no rule edit included. Locking again changes nothing. Route and asset default to the active chart's. Refused before the host told a session date. Answers the lock as trade.lock.read does: the row with that route and asset has manual true and why says so. It only tightens, so an agent holding the trader's grant may call it too.",
            permissions: &[TRADE_PERMISSION_ID],
            stale_input_safety: Some(
                "The call names the state it wants: that route and asset locked for the day; repeating it leaves the same lock.",
            ),
            posture: EDIT,
            pagination: None,
        },
        event: Some(LOCKED_EVENT_KIND),
        replay: ReplayTrace::Recorded,
    };

    fn run<A: JournalAccess>(
        input: Self,
        host: &mut H,
        _cx: &mut CallCx<'_, A>,
    ) -> Result<LockReport, ControlError> {
        let owner = host.paper();
        let account = owner.active_desk().ok_or_else(no_chart_open)?.account();
        let lock = account.trading_lock().cloned().ok_or_else(|| {
            known_error(
                codes::CAPABILITY_UNAVAILABLE,
                "this window keeps no trading lock",
                false,
            )
        })?;
        let here = account.lock_at();
        let route = match input.route.as_deref() {
            None => here.route,
            Some(id) => *ROUTES
                .iter()
                .find(|route| route.id() == id)
                .ok_or_else(|| {
                    ControlError::invalid_request(format!("route '{id}' is not sim, demo or real"))
                })?,
        };
        let asset = input.asset.as_deref().unwrap_or(here.asset);
        if asset.trim().is_empty() || asset.contains(':') {
            return Err(ControlError::invalid_request(format!(
                "asset '{asset}' is not one trade.lock.read names"
            )));
        }
        lock.lock_now(RouteAsset { route, asset })
            .map_err(invalid)?;
        Ok(lock.edit_report())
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
            module: quantick_control_wire::session::MODULE_ID,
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
                quantick_control_wire::session::MODULE_ID,
                MARK_EVENT_KIND,
                cx.actor,
                payload,
            ));
        }
        Ok(mark_view(paper.active_desk().ok_or_else(no_chart_open)?))
    }
}

/// How a client reconciles an interrupted set.
pub const READBACKS: &[Readback] = &[
    journal(
        SET_CAPABILITY_ID,
        IdempotencyPolicy::Optional,
        CHANGED_EVENT_KIND,
        "payload.asked",
        "an event after the pre-call cursor carries the caller's input as `asked`",
        &[TRADE_UNREACHABLE_TEST],
    ),
    journal(
        RESTORE_CAPABILITY_ID,
        IdempotencyPolicy::Optional,
        RESTORED_EVENT_KIND,
        "payload.asked",
        "an event after the pre-call cursor carries the caller's input as `asked`",
        &[TRADE_UNREACHABLE_TEST],
    ),
    journal(
        LOCK_NOW_CAPABILITY_ID,
        IdempotencyPolicy::Optional,
        LOCKED_EVENT_KIND,
        "payload.asked",
        "an event after the pre-call cursor carries the caller's input as `asked`",
        &[TRADE_UNREACHABLE_TEST],
    ),
    journal(
        MARK_SET_CAPABILITY_ID,
        IdempotencyPolicy::Optional,
        MARK_EVENT_KIND,
        "payload.display.lock_dashed, payload.display.break_even, payload.display.break_even_dashed",
        "an event after the pre-call cursor carries the display asked for",
        &[EVERY_OPTIONAL_TEST],
    ).replays(1, Expect::Moves, r#"{"break_even": true}"#),
];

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
    dock_call::<LockSetInput, _, _>(registry)?;
    dock_call::<LockRestoreInput, _, _>(registry)?;
    dock_call::<LockNowInput, _, _>(registry)?;
    dock_call::<LockMarkRead, _, _>(registry)?;
    dock_call::<SetLockMarkInput, _, _>(registry)
}

/// The UI behaviours these calls perform, joined into the matrix by the manifest row.
pub const BEHAVIOURS: &[UiBehaviour] = &[
    UiBehaviour {
        id: "trade.lock.day.read",
        title: "See the day against the trading lock: loss used, size allowed, pause, why locked",
        reach: "the toolbar's day signal and the day card it opens, the entry buttons' padlock",
        keys: &[(
            Source::Authored,
            "the toolbar day signal and its card, painted from the read",
        )],
        mapping: Mapping::Capabilities(&["trade.lock.read"]),
    },
    UiBehaviour {
        id: "trade.lock.rules.edit",
        title: "Choose the trading lock's rules, from the next session",
        reach: "window menu, Panels; the day card's button; the price axis menu's day-lock \
                section; the Discipline window's Save; the unreadable rules banner's Open \
                lock settings",
        keys: &[
            (Source::ToolbarAction, "OpenDiscipline"),
            (Source::MenuEntry, "Discipline rules…"),
        ],
        mapping: Mapping::Capabilities(&["trade.lock.set"]),
    },
    UiBehaviour {
        id: "trade.lock.lock_now",
        title: "Lock the chart's route and asset for the rest of the day",
        reach: "the day card's Lock now; the Discipline window's Lock now",
        keys: &[
            (Source::ToolbarAction, "LockNow"),
            (Source::Authored, "the Discipline window's Lock now"),
        ],
        mapping: Mapping::Capabilities(&["trade.lock.lock_now"]),
    },
    UiBehaviour {
        id: "trade.lock.rules.restore",
        title: "Put back the trading lock's last rules while its rules file does not read",
        reach: "the banner that stands while the rules file does not read: Restore last rules",
        keys: &[(
            Source::Authored,
            "the unreadable rules banner's Restore last rules",
        )],
        mapping: Mapping::Capabilities(&["trade.lock.restore_last_good"]),
    },
];

#[cfg(test)]
#[path = "trade_lock_tests.rs"]
mod trade_lock_tests;
