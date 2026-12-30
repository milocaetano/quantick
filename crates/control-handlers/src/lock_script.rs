//! `trade.lock.script.watch`, `.count`, `.stop`, `.inputs.set` and `.answers`:
//! the watched lock scripts as named calls. The session's list decides
//! (`quantick_session::lock_watch::saved`); what is here is the file read from
//! the strategy library, the inputs by name and the answer's shape.

use std::rc::Rc;

use quantick_control::error::ControlError;
use quantick_control::registry::RegistryError;
use quantick_control::wire::WireU64;
use quantick_control_host::actions::ActionRegistry;
use quantick_control_host::authority::TRADE_MODULE_ID;
use quantick_control_host::journal::NewEvent;
use quantick_control_wire::lock_script::{
    self as wire, ANSWERS_READ, Answer, AnswersInput, AnswersResult, Became, CountInput,
    CountResult, InputsInput, LockFile, LockInput, StopInput, StopResult, WatchInput, WatchResult,
};
use quantick_control_wire::native_indicator::{Value, accepted};
use quantick_indicators::Looser;
use quantick_indicators::javascript::{JsError, LockAnswer, LockDeclaration};
use quantick_paper::route::Actor;
use quantick_paper::trading_lock::LockHandle;
use quantick_session::lock_watch::counting::{ChartLocks, CountingLock, Outcome};
use quantick_session::lock_watch::inputs::{InputChange, LockInputs, place};
use quantick_session::lock_watch::saved::{WatchRefusal, WatchedLocks};
use quantick_session::lock_watch::{ANSWERS_KEPT, Answered, MAX_TIMEOUTS, NOT_RUN, WatchedLock};
use quantick_stores::StoreError;
use quantick_stores::script_library::{LoadedScript, ScriptLibrary};

use crate::JournalAccess;
use crate::call::{Call, CallCx, CallSpec, answer, dock_call, write_failed};
use crate::invalid;
use crate::lend::{Family, Lend};
use crate::script_strategy::{library_of, load_source};
use crate::trade_account::actor_of;

/// The watched locks' family: every call borrows the window's [`LockDesk`].
pub struct LockScripts;

impl Family for LockScripts {
    type Lent<'a> = LockDesk<'a>;
}

/// The watched locks for one call, the strategy library folder the launch
/// named (`None`: the default), and the chart in view with the day of its
/// simulator.
pub struct LockDesk<'a> {
    pub locks: &'a mut WatchedLocks,
    pub library: Option<&'a str>,
    /// The library as a caller read it beforehand; without one it is read now.
    pub read: Option<&'a Files>,
    pub chart: Option<(Rc<ChartLocks>, LockHandle)>,
}

/// The locks asked about an order on `chart`; without one, on a live chart.
fn in_force(
    locks: &WatchedLocks,
    chart: Option<&(Rc<ChartLocks>, LockHandle)>,
) -> Vec<Rc<CountingLock>> {
    chart.map_or_else(
        || locks.counting().in_force(),
        |(chart, day)| chart.in_force(day),
    )
}

/// # Errors
/// A capability is already docked.
pub fn register<H: Lend<LockScripts> + ?Sized, A: JournalAccess>(
    registry: &mut ActionRegistry<H, A>,
) -> Result<(), RegistryError> {
    dock_call::<WatchInput, H, A>(registry)?;
    dock_call::<CountInput, H, A>(registry)?;
    dock_call::<StopInput, H, A>(registry)?;
    dock_call::<InputsInput, H, A>(registry)?;
    dock_call::<AnswersInput, H, A>(registry)
}

/// Outside a replay's trace, as every call here: the watch reads what a run
/// does and is no part of it.
const fn journaled(spec: quantick_control_host::authority::Spec, kind: &'static str) -> CallSpec {
    CallSpec {
        event: Some(kind),
        ..CallSpec::untraced(spec)
    }
}

fn by_agent<A>(cx: &CallCx<'_, A>) -> bool {
    actor_of(cx.actor) == Actor::Agent
}

impl<H: Lend<LockScripts> + ?Sized> Call<H> for CountInput {
    type Input = Self;
    type Answer = CountResult;
    const SPEC: CallSpec = journaled(wire::COUNT, wire::COUNTED_EVENT_KIND);

    fn run<A: JournalAccess>(
        input: Self,
        host: &mut H,
        cx: &mut CallCx<'_, A>,
    ) -> Result<CountResult, ControlError> {
        let CountInput { row, counts } = input;
        let locks = host.lend().locks;
        (locks.count(&row, counts, by_agent(cx))).map_err(refused)?;
        Ok(CountResult {
            waits_until_next_session: locks.counting().waits(&row),
            row,
            counts,
        })
    }
}

impl<H: Lend<LockScripts> + ?Sized> Call<H> for WatchInput {
    type Input = Self;
    type Answer = WatchResult;
    const SPEC: CallSpec = journaled(wire::WATCH, wire::WATCHED_EVENT_KIND);

    fn run<A: JournalAccess>(
        input: Self,
        host: &mut H,
        cx: &mut CallCx<'_, A>,
    ) -> Result<WatchResult, ControlError> {
        let LockDesk {
            locks,
            library,
            chart,
            ..
        } = host.lend();
        let source = load_source(library, &input.script)?;
        let (row, asset) = (input.row.as_deref(), input.asset.as_deref());
        let (lock, dropped) =
            (locks.watch(&input.script, &source, row, asset, by_agent(cx))).map_err(refused)?;
        let lock = lock.clone();
        Ok(WatchResult {
            lock: watched(
                locks,
                &in_force(locks, chart.as_ref()),
                &lock,
                LockFile::Same,
            ),
            inputs_dropped: dropped.iter().map(ToString::to_string).collect(),
        })
    }
}

impl<H: Lend<LockScripts> + ?Sized> Call<H> for StopInput {
    type Input = Self;
    type Answer = StopResult;
    const SPEC: CallSpec = CallSpec::untraced(wire::STOP);

    fn run<A: JournalAccess>(
        input: Self,
        host: &mut H,
        cx: &mut CallCx<'_, A>,
    ) -> Result<StopResult, ControlError> {
        let locks = host.lend().locks;
        let stopped = (locks.stop(&input.row, by_agent(cx))).map_err(refused)?;
        let result = StopResult {
            waits_until_next_session: locks.counting().waits(&input.row),
            row: input.row,
            stopped,
        };
        if stopped {
            let kind = wire::STOPPED_EVENT_KIND;
            (cx.access).record_event(NewEvent::by(
                TRADE_MODULE_ID,
                kind,
                cx.actor,
                answer(&result)?,
            ));
        }
        Ok(result)
    }
}

impl<H: Lend<LockScripts> + ?Sized> Call<H> for InputsInput {
    type Input = Self;
    type Answer = wire::WatchedLock;
    const SPEC: CallSpec = journaled(wire::INPUTS, wire::INPUTS_EVENT_KIND);

    fn run<A: JournalAccess>(
        input: Self,
        host: &mut H,
        cx: &mut CallCx<'_, A>,
    ) -> Result<wire::WatchedLock, ControlError> {
        let LockDesk {
            locks,
            library,
            chart,
            ..
        } = host.lend();
        let lock = (locks.watch.locks().iter())
            .find(|lock| lock.id == input.row)
            .ok_or_else(|| refused(locks.unlisted(&input.row)))?;
        let mut changes = Vec::with_capacity(input.values.len());
        for (name, value) in input.values {
            let at = place(&lock.declaration, &name)
                .map_err(|refusal| invalid(format!("{}: {refusal}", input.row)))?;
            let spec = &lock.declaration.inputs[at];
            let value = value.map(|value| value.validate(spec)).transpose();
            changes.push(InputChange {
                name,
                value: value.map_err(invalid)?,
            });
        }
        let lock = (locks.set_inputs(&input.row, &changes, by_agent(cx)))
            .map_err(refused)?
            .clone();
        let file = file_state(&library_of(library), &lock.script, &lock.source);
        let in_force = in_force(locks, chart.as_ref());
        Ok(watched(locks, &in_force, &lock, file))
    }
}

impl<H: Lend<LockScripts> + ?Sized> Call<H> for AnswersInput {
    type Input = Self;
    type Answer = AnswersResult;
    const SPEC: CallSpec = CallSpec::untraced(wire::ANSWERS);

    fn run<A: JournalAccess>(
        input: Self,
        host: &mut H,
        _: &mut CallCx<'_, A>,
    ) -> Result<AnswersResult, ControlError> {
        let limit = usize::try_from(input.limit.unwrap_or(ANSWERS_READ)).unwrap_or(usize::MAX);
        if !(1..=ANSWERS_KEPT).contains(&limit) {
            return Err(invalid(format!("limit is 1 to {ANSWERS_KEPT}")));
        }
        let LockDesk {
            locks,
            library,
            read,
            chart,
        } = host.lend();
        let now;
        let file: &dyn Fn(&str, &str) -> LockFile = match read {
            Some(read) => read,
            None => {
                now = files(library);
                &now
            }
        };
        let in_force = in_force(locks, chart.as_ref());
        let mut listed: Vec<_> = (locks.watch.locks().iter())
            .map(|lock| watched(locks, &in_force, lock, file(&lock.script, &lock.source)))
            .collect();
        listed.extend(locks.broken().map(|(saved, fault)| wire::WatchedLock {
            row: saved.id.clone(),
            script: saved.script.clone(),
            asset: saved.asset.clone(),
            title: None,
            summary: None,
            meter: None,
            inputs: None,
            inputs_in_force: still(locks, &in_force, &saved.id),
            file: file(&saved.script, &saved.source),
            not_asked: Some(does_not_load(fault)),
            counts: saved.counts,
            waits_until_next_session: locks.counting().waits(&saved.id),
            standing: standing(locks, &saved.id),
        }));
        let kept: Vec<&Answered> = locks.watch.after(0).collect();
        let sequence = |answer: Option<&&Answered>| {
            WireU64::new(answer.map_or(0, |answered| answered.sequence))
        };
        let new = match input.after {
            None => &kept[kept.len().saturating_sub(limit)..],
            Some(after) => {
                let from = kept.partition_point(|answered| answered.sequence <= after.get());
                &kept[from..kept.len().min(from + limit)]
            }
        };
        Ok(AnswersResult {
            locks: listed,
            list_problem: locks.problem(),
            counting_today: (locks.counting().in_force().iter())
                .map(|lock| lock.saved.id.clone())
                .collect(),
            decisions_problem: locks.not_kept().map(str::to_owned),
            answers: new.iter().map(|answered| told(answered)).collect(),
            last_sequence: sequence(kept.last()),
            oldest_sequence: sequence(kept.first()),
            orders_lost: WireU64::new(locks.watch.lost()),
        })
    }
}

/// What passes by itself, a busy disk or script engine, may be tried again; a
/// list that cannot change this session may not, and the rest are the caller's
/// to correct.
fn refused(refusal: WatchRefusal) -> ControlError {
    let retryable = match &refusal {
        WatchRefusal::NotSaved(StoreError::Refused(_)) => false,
        WatchRefusal::NotSaved(_) => true,
        WatchRefusal::Script(fault) if fault.code == NOT_RUN => true,
        _ => return invalid(refusal),
    };
    ControlError {
        retryable,
        ..write_failed("watched_locks_not_changed", refusal.to_string())
    }
}

/// Why a kept lock is not asked, whose text gives `fault`.
#[must_use]
pub fn does_not_load(fault: &JsError) -> String {
    format!("it does not load: {fault}")
}

/// Why a watched lock is no longer asked; `None` while it is.
#[must_use]
pub fn not_asked(lock: &WatchedLock) -> Option<String> {
    (lock.timeouts >= MAX_TIMEOUTS).then(|| {
        format!("it ran out of time {MAX_TIMEOUTS} times in a row; watch it again to ask it")
    })
}

/// What became of the files of the scripts in `library`, the strategy library's
/// folder (`None`: the default), by a script's name and the text in use.
pub fn files(library: Option<&str>) -> impl Fn(&str, &str) -> LockFile {
    let library = library_of(library);
    move |script, source| file_state(&library, script, source)
}

/// What became of a script's file, by its name and the text in use.
pub type Files = Box<dyn Fn(&str, &str) -> LockFile + Send>;

/// [`files`] with every script read now: asking it opens no file.
#[must_use]
pub fn files_read(library: Option<&str>) -> Files {
    let (library, read) = library_of(library);
    let entries = 0..library.entries().len();
    let loaded: Vec<_> = entries.filter_map(|at| library.load_at(at)).collect();
    let unlisted = read.is_err();
    Box::new(move |script, source| {
        let found = library.index_of(script).and_then(|at| loaded.get(at));
        against(found, unlisted, source)
    })
}

/// `read` says whether the library's folder could be read at all: a file it
/// does not show is not gone then.
fn file_state<E>(
    (library, read): &(ScriptLibrary, Result<bool, E>),
    script: &str,
    source: &str,
) -> LockFile {
    against(Some(&library.load(script)), read.is_err(), source)
}

fn against(found: Option<&LoadedScript>, unlisted: bool, source: &str) -> LockFile {
    match found {
        Some(LoadedScript::Read { text, .. }) if text == source => LockFile::Same,
        Some(LoadedScript::Read { .. }) => LockFile::Edited,
        Some(LoadedScript::Unreadable { .. }) => LockFile::Unreadable,
        _ if unlisted => LockFile::Unreadable,
        _ => LockFile::Missing,
    }
}

/// What [`WatchedLocks::still`] says of `script`.
fn still(
    locks: &WatchedLocks,
    in_force: &[Rc<CountingLock>],
    script: &str,
) -> Option<Vec<LockInput>> {
    let (declaration, inputs) = locks.still(script, in_force)?;
    Some(values(declaration, inputs))
}

/// `inputs`, of the lock that declares `declaration`.
fn values(declaration: &LockDeclaration, inputs: &LockInputs) -> Vec<LockInput> {
    let declared = declaration.inputs.iter().zip(&declaration.details);
    declared
        .zip(&inputs.values)
        .map(|((spec, details), value)| LockInput {
            name: spec.name().to_owned(),
            title: spec.title().to_owned(),
            value: Value::from_input(value),
            takes: accepted(spec),
            unit: details.unit.clone(),
            hint: details.hint.clone(),
            looser: details.looser.map(|looser| {
                let way = match looser {
                    Looser::Up => "up",
                    Looser::Down => "down",
                };
                way.to_owned()
            }),
        })
        .collect()
}

fn watched(
    locks: &WatchedLocks,
    in_force: &[Rc<CountingLock>],
    lock: &WatchedLock,
    file: LockFile,
) -> wire::WatchedLock {
    wire::WatchedLock {
        row: lock.id.clone(),
        script: lock.script.clone(),
        asset: lock.asset.clone(),
        title: Some(lock.declaration.title.clone()),
        summary: lock.declaration.summary_of(&lock.inputs.values),
        meter: locks.counting().meter(&lock.id).and_then(wire::meter),
        inputs: Some(values(&lock.declaration, &lock.inputs)),
        inputs_in_force: still(locks, in_force, &lock.id),
        file,
        not_asked: not_asked(lock),
        counts: lock.counts,
        waits_until_next_session: locks.counting().waits(&lock.id),
        standing: standing(locks, &lock.id),
    }
}

/// What the row `id` last said stands against any entry on the chart in view.
fn standing(locks: &WatchedLocks, id: &str) -> Option<String> {
    let asked = locks.counting().standing();
    let (_, said) = (asked.into_iter()).find(|(lock, _)| lock.saved.id == id)?;
    Some(match said? {
        Ok(LockAnswer::Refuse(why, _)) => format!("refuse: {why}"),
        Ok(LockAnswer::Warn(why, _)) => format!("warn: {why}"),
        Ok(LockAnswer::Nothing | LockAnswer::Trim { .. }) => "nothing".to_owned(),
        Err(fault) => format!("fault: {fault}"),
    })
}

fn told(answered: &Answered) -> Answer {
    Answer {
        sequence: WireU64::new(answered.sequence),
        utc_ms: answered.utc_ms,
        row: answered.row.clone(),
        route: answered.route.id().to_owned(),
        replay: answered.replay,
        question: (&answered.ask).into(),
        missing: (answered.missing.iter())
            .map(|(name, _)| name.clone())
            .collect(),
        answer: (&answered.answer).into(),
        took_us: (answered.spent)
            .map(|spent| WireU64::new(u64::try_from(spent.as_micros()).unwrap_or(u64::MAX))),
        order: answered.outcome.as_ref().map(became),
    }
}

fn became(outcome: &Outcome) -> Became {
    let text = |quantity: &rust_decimal::Decimal| quantity.normalize().to_string();
    match outcome {
        Outcome::Refused => Became::Refused,
        Outcome::RefusedAfter(reason) => Became::RefusedByTradingLock {
            reason: reason.clone(),
        },
        Outcome::NotSent => Became::NotSent,
        Outcome::Sent(quantity) => Became::Sent {
            quantity: text(quantity),
        },
        Outcome::Rejected(quantity, reason) => Became::Rejected {
            quantity: text(quantity),
            reason: reason.clone(),
        },
    }
}
