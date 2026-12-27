//! `trade.lock.script.watch`, `.stop`, `.inputs.set` and `.answers`: the
//! watched lock scripts as named calls. The session's list decides
//! (`quantick_session::lock_watch::saved`); what is here is the file read from
//! the strategy library, the inputs by name and the answer's shape.

use quantick_control::error::ControlError;
use quantick_control::registry::RegistryError;
use quantick_control::wire::WireU64;
use quantick_control_host::actions::ActionRegistry;
use quantick_control_wire::lock_script::{
    self as wire, ANSWERS_READ, Answer, AnswersInput, AnswersResult, InputsInput, LockFile,
    LockInput, StopInput, StopResult, WatchInput,
};
use quantick_control_wire::native_indicator::Value;
use quantick_indicators::script_runtime::is_javascript;
use quantick_session::lock_watch::saved::{WatchRefusal, WatchedLocks};
use quantick_session::lock_watch::{ANSWERS_KEPT, Answered, MAX_TIMEOUTS, WatchedLock};
use quantick_stores::script_library::{LoadedScript, ScriptLibrary};

use crate::JournalAccess;
use crate::call::{Call, CallCx, CallSpec, dock_call, write_failed};
use crate::invalid;
use crate::lend::{Family, Lend};
use crate::script_strategy::{library_of, load_source};

/// The watched locks' family: every call borrows the window's [`LockDesk`].
pub struct LockScripts;

impl Family for LockScripts {
    type Lent<'a> = LockDesk<'a>;
}

/// The watched locks for one call, and the strategy library folder the launch
/// named (`None`: the default).
pub struct LockDesk<'a> {
    pub locks: &'a mut WatchedLocks,
    pub library: Option<&'a str>,
}

/// # Errors
/// A capability is already docked.
pub fn register<H: Lend<LockScripts> + ?Sized, A: JournalAccess>(
    registry: &mut ActionRegistry<H, A>,
) -> Result<(), RegistryError> {
    dock_call::<WatchInput, H, A>(registry)?;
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

impl<H: Lend<LockScripts> + ?Sized> Call<H> for WatchInput {
    type Input = Self;
    type Answer = wire::WatchedLock;
    const SPEC: CallSpec = journaled(wire::WATCH, wire::WATCHED_EVENT_KIND);

    fn run<A: JournalAccess>(
        input: Self,
        host: &mut H,
        _: &mut CallCx<'_, A>,
    ) -> Result<wire::WatchedLock, ControlError> {
        let LockDesk { locks, library } = host.lend();
        if !is_javascript(&input.script) {
            return Err(invalid(quantick_indicators::script_runtime::NOT_JAVASCRIPT));
        }
        let source = load_source(library, &input.script)?;
        let lock = locks.watch(&input.script, &source).map_err(refused)?;
        Ok(watched(lock, LockFile::Same))
    }
}

impl<H: Lend<LockScripts> + ?Sized> Call<H> for StopInput {
    type Input = Self;
    type Answer = StopResult;
    const SPEC: CallSpec = journaled(wire::STOP, wire::STOPPED_EVENT_KIND);

    fn run<A: JournalAccess>(
        input: Self,
        host: &mut H,
        _: &mut CallCx<'_, A>,
    ) -> Result<StopResult, ControlError> {
        let stopped = host.lend().locks.stop(&input.script).map_err(refused)?;
        Ok(StopResult {
            script: input.script,
            stopped,
        })
    }
}

impl<H: Lend<LockScripts> + ?Sized> Call<H> for InputsInput {
    type Input = Self;
    type Answer = wire::WatchedLock;
    const SPEC: CallSpec = journaled(wire::INPUTS, wire::INPUTS_EVENT_KIND);

    fn run<A: JournalAccess>(
        input: Self,
        host: &mut H,
        _: &mut CallCx<'_, A>,
    ) -> Result<wire::WatchedLock, ControlError> {
        let LockDesk { locks, library } = host.lend();
        let lock = (locks.watch.locks().iter())
            .find(|lock| lock.script == input.script)
            .ok_or_else(|| refused(WatchRefusal::NotWatched(input.script.clone())))?;
        let declared = &lock.declaration.inputs;
        let mut values = lock.inputs.clone();
        for (name, value) in &input.values {
            let at = (declared.iter())
                .position(|spec| spec.name() == name)
                .ok_or_else(|| invalid(format!("{} has no input {name}", input.script)))?;
            values[at] = value.validate(&declared[at]).map_err(invalid)?;
        }
        let lock = locks.set_inputs(&input.script, values).map_err(refused)?;
        let file = file_state(&library_of(library).0, &lock.script, &lock.source);
        Ok(watched(lock, file))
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
        let LockDesk { locks, library } = host.lend();
        let (library, _) = library_of(library);
        let file = |script: &str, source: &str| file_state(&library, script, source);
        let mut listed: Vec<_> = (locks.watch.locks().iter())
            .map(|lock| watched(lock, file(&lock.script, &lock.source)))
            .collect();
        listed.extend(locks.broken().map(|(saved, fault)| wire::WatchedLock {
            script: saved.script.clone(),
            title: None,
            inputs: Vec::new(),
            file: file(&saved.script, &saved.source),
            not_asked: Some(format!("it does not load: {fault}")),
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
            answers: new.iter().map(|answered| answer(answered)).collect(),
            last_sequence: sequence(kept.last()),
            oldest_sequence: sequence(kept.first()),
            orders_lost: WireU64::new(locks.watch.lost()),
        })
    }
}

/// A change the disk did not take may be tried again; the rest are the
/// caller's to correct.
fn refused(refusal: WatchRefusal) -> ControlError {
    match refusal {
        WatchRefusal::NotSaved(_) => write_failed("watched_locks_not_saved", refusal.to_string()),
        _ => invalid(refusal),
    }
}

fn file_state(library: &ScriptLibrary, script: &str, source: &str) -> LockFile {
    match library.load(script) {
        LoadedScript::Read { text, .. } if text == source => LockFile::Same,
        LoadedScript::Read { .. } => LockFile::Edited,
        LoadedScript::Unreadable { .. } => LockFile::Unreadable,
        LoadedScript::Missing { .. } => LockFile::Missing,
    }
}

fn watched(lock: &WatchedLock, file: LockFile) -> wire::WatchedLock {
    let inputs = lock.declaration.inputs.iter().zip(&lock.inputs);
    wire::WatchedLock {
        script: lock.script.clone(),
        title: Some(lock.declaration.title.clone()),
        inputs: inputs
            .map(|(spec, value)| LockInput {
                name: spec.name().to_owned(),
                title: spec.title().to_owned(),
                value: Value::from_input(value),
            })
            .collect(),
        file,
        not_asked: (lock.timeouts >= MAX_TIMEOUTS).then(|| {
            format!("it ran out of time {MAX_TIMEOUTS} times in a row; watch it again to ask it")
        }),
    }
}

fn answer(answered: &Answered) -> Answer {
    Answer {
        sequence: WireU64::new(answered.sequence),
        utc_ms: answered.utc_ms,
        script: answered.script.clone(),
        route: answered.route.id().to_owned(),
        replay: answered.replay,
        question: (&answered.ask).into(),
        missing: (answered.missing.iter())
            .map(|(name, _)| name.clone())
            .collect(),
        answer: (&answered.answer).into(),
        took_us: (answered.spent)
            .map(|spent| WireU64::new(u64::try_from(spent.as_micros()).unwrap_or(u64::MAX))),
    }
}
