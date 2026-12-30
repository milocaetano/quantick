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
//! which shares the host's one lock - or, while its chart plays a recording,
//! answers with that recording's own day (`replay` true), whose rules are still
//! the host's: an edit always goes there. It turns a refused entry into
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
use quantick_control_host::authority::{
    COCKPIT_PERMISSIONS, DURABLE, Posture, READ, Spec, TRADE_MODULE_ID, TRADE_PERMISSION_ID,
};
use quantick_control_host::journal::NewEvent;
use quantick_indicators::javascript::LockAnswer;
use quantick_operability::{Mapping, Source, UiBehaviour};
use quantick_paper::PaperAccount;
use quantick_paper::account::SCRIPT_LOCK;
use quantick_paper::trading_lock::{
    LockHandle, LockMarks, LockReport, LockRules, MarkDisplay, MovedSection, Preset, ROUTES,
    Reason, RouteAsset,
};
use quantick_session::lock_watch::counting::StandingAnswer;
use quantick_session::paper::SharedChange;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::JournalAccess;
use crate::call::{Call, CallCx, CallSpec, dock_call};
use crate::invalid;
use crate::lend::Lend;
use crate::trade::{Paper, TRADE, TradeDesk, no_chart_open};
use quantick_control_wire::command::{CommandId, Invoke};
use quantick_control_wire::lock_script::ANSWERS_CAPABILITY_ID;
use quantick_control_wire::trade_lock::{
    CHANGED_EVENT_KIND, LOCK_NOW_CAPABILITY_ID, LOCKED_EVENT_KIND, MARK_EVENT_KIND,
    MARK_READ_CAPABILITY_ID, MARK_SET_CAPABILITY_ID, READ_CAPABILITY_ID, RESTORE_CAPABILITY_ID,
    RESTORED_EVENT_KIND, SET_CAPABILITY_ID,
};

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

/// The trading lock, and the lock scripts beside it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, JsonSchema)]
pub struct LockRead {
    #[serde(flatten)]
    pub lock: LockReport,
    /// The counting lock scripts asked what stands against any entry of the
    /// active chart now; absent while there is none, and on a broker's route.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub scripts: Vec<ScriptStanding>,
    /// Closes by the lock that were due before a restart and not confirmed.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub unconfirmed_closes: Vec<String>,
    /// Rules sections that no longer apply, as a family holds their symbol now.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub moved_sections: Vec<MovedSection>,
}

/// One lock script's hint on the entry buttons.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, JsonSchema)]
pub struct ScriptStanding {
    /// The row's id.
    pub script: String,
    /// Absent until it answered.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub says: Option<StandingWord>,
}

/// Its kind of answer; the sentence is the script's text, which
/// `trade.lock.script.answers` reads.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum StandingWord {
    Nothing,
    Warn,
    /// The entry buttons are held.
    Refuse,
    /// It did not answer, which holds no button.
    Fault,
}

impl StandingWord {
    const fn of(said: &StandingAnswer) -> Self {
        match said {
            Ok(LockAnswer::Refuse(..)) => Self::Refuse,
            Ok(LockAnswer::Warn(..)) => Self::Warn,
            Ok(LockAnswer::Nothing | LockAnswer::Trim { .. }) => Self::Nothing,
            Err(_) => Self::Fault,
        }
    }
}

/// An entry the trading lock, or a lock script, refused: the rule and the number in the
/// message, the rule's id in `details.trading_lock`. Nothing was sent.
#[must_use]
pub fn locked_error(refusal: &Reason) -> ControlError {
    let mut error = ControlError::known(codes::PERMISSION_DENIED, &refusal.sentence, false);
    error.context.details = Some(json!({ "trading_lock": refusal.rule.id }));
    error.context.next_steps = vec![if refusal.rule == SCRIPT_LOCK {
        format!("call {ANSWERS_CAPABILITY_ID} to see which locks count and what each said")
    } else {
        format!("call {READ_CAPABILITY_ID} to see what stands and until when")
    }];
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

/// The lock `which` picks on the active desk's account.
fn active_lock<H: Lend<Paper> + ?Sized>(
    host: &mut H,
    which: fn(&PaperAccount) -> Option<&LockHandle>,
) -> Result<LockHandle, ControlError> {
    let owner = host.lend();
    let desk = owner.active_desk().ok_or_else(no_chart_open)?;
    which(desk.account()).cloned().ok_or_else(no_lock)
}

fn no_lock() -> ControlError {
    ControlError::known(
        codes::CAPABILITY_UNAVAILABLE,
        "this window keeps no trading lock",
        false,
    )
}

impl<H: Lend<Paper> + ?Sized> Call<H> for LockReadInput {
    type Input = Self;
    type Answer = LockRead;

    const SPEC: CallSpec = CallSpec {
        spec: Spec {
            id: READ_CAPABILITY_ID,
            module: TRADE_MODULE_ID,
            title: "Read the trading lock",
            description: "Reads the trader's day discipline: the rules in force today and their mode (refuse or warn), the rules tomorrow starts with (from midnight in the app's time zone), if they were changed, and for SIM, DEMO and REAL the day's result in points, the open positions' result, the loss the daily limit counts with them, the budget left, the size an entry may leave now (0 while no entry goes; an entry over it is trimmed to it), the pause left, the loss at which the auto-flatten fires and whether it fired, whether entries are locked and why (with no rule named, why alone says it: the cutoff, the trader's own lock, or a lock that should be on and cannot answer, with what to do), and when an edit made now would take effect (today while the day has no activity and no position is held, else tomorrow; an agent's loosening waits for tomorrow whatever it says), and whether the trader's rules file read: while rules_file is unreadable it names the file, the reason and whether the last rules that read can be put back (trade.lock.restore_last_good). While the disk refuses a write, not_saved names the file and why: rules are in use but a restart would lose them, day is today's losses and locks a restart would forget. While day_unread is there, the saved day did not read, and today's earlier losses and locks may be missing. day_disagreement: its two files differ; the stricter answer stands. While replay is true the chart plays a recording and this is that recording's own day and clock, the simulator only: the live day is read on a live chart. moved_sections names each assets section that no longer applies because its symbol now belongs to a family, and the section to use instead. unconfirmed_closes: closes by the lock that were due before the app was last closed today and never shown done; none is sent again, so the position has to be checked in the terminal. scripts lists the lock scripts that count and say, without an order, what stands against any entry of the active chart: refuse holds its entry buttons, a hint only, as each order is still asked about; trade.lock.script.answers has their sentences. Changes nothing.",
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
    ) -> Result<LockRead, ControlError> {
        let lock = active_lock(host, PaperAccount::trading_lock)?.report();
        let owner = host.lend();
        let desk = owner.active_desk().ok_or_else(no_chart_open)?;
        let scripts = (desk.scripts_standing().into_iter())
            .map(|(script, said)| ScriptStanding {
                script,
                says: said.as_ref().map(StandingWord::of),
            })
            .collect();
        Ok(LockRead {
            unconfirmed_closes: lock.unconfirmed_closes.clone(),
            moved_sections: lock.moved_sections.clone(),
            lock,
            scripts,
        })
    }
}

impl<H: Lend<Paper> + ?Sized> Call<H> for LockSetInput {
    type Input = Self;
    type Answer = LockReport;

    const SPEC: CallSpec = CallSpec {
        spec: Spec {
            id: SET_CAPABILITY_ID,
            module: TRADE_MODULE_ID,
            title: "Edit the trading lock's rules",
            description: "Sets the trader's day discipline from a preset (the mode and each asset's own rules stay) or the whole rules; an assets section replaces them for that asset (enabled false frees it). While today has no activity (no close, fired auto-flatten or losing run) and no position is held, the edit takes effect today; else tomorrow, from midnight in the app's time zone, so loosening never unlocks today. An agent's loosening always waits for tomorrow, and is refused before any date is told. Answers as trade.lock.read, less scripts, moved_sections, unconfirmed_closes; edit_takes_effect says which date, next_rules what waits. Trader's grant only.",
            permissions: &[TRADE_PERMISSION_ID],
            stale_input_safety: Some(
                "The rules it names replace the rules wanted, whatever they were.",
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
        let lock = active_lock(host, PaperAccount::host_lock)?;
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

impl<H: Lend<Paper> + ?Sized> Call<H> for LockRestoreInput {
    type Input = Self;
    type Answer = LockReport;

    const SPEC: CallSpec = CallSpec {
        spec: Spec {
            id: RESTORE_CAPABILITY_ID,
            module: TRADE_MODULE_ID,
            title: "Restore the trading lock's last rules",
            description: "While trade.lock.read says rules_file is unreadable and last_good is true, puts back the last rules the trader's file held when it read: they become the rules wanted and, like any set by the same actor, today's while the day is quiet; and today's even after activity while no position is open, unless that would loosen rules today already stands under. The unreadable file is kept aside as trading-lock.unreadable-<ms>.toml before the rules are written back. The rules are the trader's own, so an agent's call takes effect like his. Refused while the file reads or no copy is kept; nothing changes then. Answers the lock as trade.lock.read does.",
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
        let lock = active_lock(host, PaperAccount::host_lock)?;
        lock.restore_last_good(crate::trade_account::actor_of(cx.actor))
            .map_err(invalid)?;
        Ok(lock.edit_report())
    }

    fn entry(asked: Value, answer: &Value) -> Value {
        json!({ "asked": asked, "rules": answer["rules"] })
    }
}

/// Lock now as the toolbar and the Discipline window press it: the active
/// chart's route and asset.
#[must_use]
pub fn lock_now() -> Invoke {
    Invoke::new(
        CommandId::new(LOCK_NOW_CAPABILITY_ID),
        &LockNowInput::default(),
    )
}

/// The Discipline window's Save: the whole of `rules`.
#[must_use]
pub fn set_rules(rules: LockRules) -> Invoke {
    let input = LockSetInput {
        preset: None,
        rules: Some(rules),
    };
    Invoke::new(CommandId::new(SET_CAPABILITY_ID), &input)
}

/// The unreadable rules banner's Restore last rules.
#[must_use]
pub fn restore() -> Invoke {
    Invoke::new(CommandId::new(RESTORE_CAPABILITY_ID), &LockRestoreInput {})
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

impl<H: Lend<Paper> + ?Sized> Call<H> for LockNowInput {
    type Input = Self;
    type Answer = LockReport;

    const SPEC: CallSpec = CallSpec {
        spec: Spec {
            id: LOCK_NOW_CAPABILITY_ID,
            module: TRADE_MODULE_ID,
            title: "Lock a route and asset for the rest of the day",
            description: "The trader's own lock: from now until midnight in the app's time zone every entry that opens or grows a position on that route and asset is refused, in warn mode too; closes, reductions and cancels still go, and other assets and routes are untouched, but for a family the asset became part of. It is kept with the day, so a restart keeps it, and nothing lifts it before then, no rule edit included. Locking again changes nothing. Route and asset default to the active chart's; sim on a chart playing a recording locks that recording's own day, which no file keeps. Refused before the host told a session date. Answers the lock as trade.lock.read does: the row with that route and asset has manual true and why says so. It only tightens, so an agent holding the trader's grant may call it too.",
            permissions: &[TRADE_PERMISSION_ID],
            stale_input_safety: Some(
                "The call names the state it wants: that route and asset locked for the day; repeating it leaves the same lock.",
            ),
            posture: EDIT,
            pagination: None,
        },
        event: Some(LOCKED_EVENT_KIND),
        replay: ReplayTrace::AgentsOnly,
    };

    fn run<A: JournalAccess>(
        input: Self,
        host: &mut H,
        _cx: &mut CallCx<'_, A>,
    ) -> Result<LockReport, ControlError> {
        let owner = host.lend();
        let account = owner.active_desk().ok_or_else(no_chart_open)?.account();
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
        let lock = account.lock_on(route).cloned().ok_or_else(no_lock)?;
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
    /// The lock mark as a dashed line across the pane.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lock_dashed: Option<bool>,
    /// Show the break-even mark.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub break_even: Option<bool>,
    /// The break-even mark as a dashed line across the pane.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub break_even_dashed: Option<bool>,
    /// The lock mark, not dashed, as a tick (`true`) or a tag.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lock_tick: Option<bool>,
    /// The same for break-even.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub break_even_tick: Option<bool>,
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

impl<H: Lend<Paper> + ?Sized> Call<H> for LockMarkRead {
    type Input = LockReadInput;
    type Answer = LockMarkView;

    const SPEC: CallSpec = CallSpec {
        spec: Spec {
            id: MARK_READ_CAPABILITY_ID,
            module: TRADE_MODULE_ID,
            title: "Read the trading lock's price-axis marks",
            description: "Reads where the day-lock and break-even marks stand on the active chart and how they are drawn. The lock price is where closing the open position would bring the day's counted loss to the daily limit; the break-even price is where closing it would bring the day's result back to zero. With a position open there is one side, from its average entry and size; flat there are two, a long and a short, for an entry of the ticket's quantity at the last price. Answers the route, the reference price, the quantity, the limit and the day's result in points times contracts, whether the day is locked already (then no lock price stands), and the display: each mark as a dashed line, else a tag or a tick, and whether break-even is shown. Absent marks mean the daily-loss rule is off or nothing to measure from yet. Changes nothing.",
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
        let owner = host.lend();
        Ok(mark_view(owner.active_desk().ok_or_else(no_chart_open)?))
    }
}

impl<H: Lend<Paper> + ?Sized> Call<H> for SetLockMarkInput {
    type Input = Self;
    type Answer = LockMarkView;

    const SPEC: CallSpec = CallSpec {
        spec: Spec {
            id: MARK_SET_CAPABILITY_ID,
            module: quantick_control_wire::session::MODULE_ID,
            title: "Set how the trading lock's marks draw",
            description: "Sets how the day-lock and break-even marks draw on the price axis of every chart: each as a dashed line across the pane, else as a tag (name and price at the axis) or a small tick there, and whether the break-even mark is shown. A choice left out stays as it is; an empty call only reads. The choice is remembered across restarts. A display preference: it changes no rule, order, position or stored trade. Answers what `trade.lock.mark.read` does.",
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
        let mut owner = host.lend();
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
            lock_tick: input.lock_tick.unwrap_or(was.lock_tick),
            break_even_tick: input.break_even_tick.unwrap_or(was.break_even_tick),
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

/// Dock the reads and the display set beside the trade calls.
///
/// # Errors
///
/// The capability is already docked.
pub fn register<H, A>(registry: &mut ActionRegistry<H, A>) -> Result<(), RegistryError>
where
    H: Lend<Paper> + ?Sized,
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
        id: "trade.lock.rules.edit",
        title: "Choose the trading lock's rules",
        keys: &[(Source::MenuEntry, "Discipline rules…")],
        mapping: Mapping::Capabilities(&["trade.lock.set"]),
    },
    UiBehaviour {
        id: "trade.lock.lock_now",
        title: "Lock the chart's route and asset for the rest of the day",
        keys: &[(Source::ToolbarAction, "LampAct")],
        mapping: Mapping::Capabilities(&["trade.lock.lock_now"]),
    },
];

#[cfg(test)]
#[path = "trade_lock_tests.rs"]
mod trade_lock_tests;
