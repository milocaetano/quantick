//! The check a save makes: one pass over the history that stops once it has
//! spent [`PASS_FUEL`], so a slow script cannot hold the window.
//!
//! The engine does not say what a call spent, so every load and call counts
//! as the whole fuel it was given. The shell's deadline follows that fuel, so
//! the same sum bounds the pass's time.

use std::cell::RefCell;

use quantick_indicators::javascript::{BAR_FUEL, BATCH_BARS, JsScript, ScriptKind};
use quantick_indicators::script_runtime::{Script, ScriptFault, ScriptLimits, ScriptRuntime};
use serde_json::Value;

use super::{Diagnostic, HistoricalClose, indicator_bars};

/// What one pass may be given: 13 times one bar's fuel, which the shell's
/// deadline of 20 ms a bar holds to 260 ms. It covers the load, the declaring
/// run and the 11 calls that take 500 bars.
const PASS_FUEL: u64 = 13 * BAR_FUEL;

/// The bars of the first call. Each later one doubles, up to [`BATCH_BARS`],
/// so a slow script still commits its first bars before a call runs out.
const FIRST_BARS: usize = 4;

/// What a save needs of a source that passed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SaveCheck {
    pub title: String,
    pub strategy: bool,
    /// How many bars ran, from the oldest: fewer than the history when the
    /// pass spent its fuel first.
    pub bars: usize,
}

/// Loads `source` and runs it once over `history`, oldest bar first, until
/// the bars or the pass's fuel run out. Neither end is an error.
///
/// # Errors
///
/// The first fault of the load or of a bar the pass reached.
pub fn check_save(
    source: &str,
    history: &[HistoricalClose],
    runtime: &'static dyn ScriptRuntime,
) -> Result<SaveCheck, Diagnostic> {
    PASS.set(Some(Pass {
        runtime,
        left: PASS_FUEL,
        stopped: false,
        thrown: None,
    }));
    let checked = run(source, history);
    PASS.set(None);
    checked
}

fn run(source: &str, history: &[HistoricalClose]) -> Result<SaveCheck, Diagnostic> {
    let mut script = JsScript::load(&Capped, source)?;
    let bars = indicator_bars(history);
    let (mut done, mut take) = (0, FIRST_BARS);
    while done < bars.len() {
        let end = bars.len().min(done + take);
        match script.run(&bars[done..end], &Value::Null, |_| {}) {
            Ok(()) => done = end,
            Err((ran, _)) if stopped() => {
                done += ran;
                break;
            }
            Err((_, error)) => return Err(error.into()),
        }
        take = (take * 2).min(BATCH_BARS);
    }
    let declared = script.declaration();
    Ok(SaveCheck {
        title: declared.title.clone(),
        strategy: declared.kind == ScriptKind::Strategy,
        bars: done,
    })
}

thread_local! {
    /// The pass this thread is running. A script host keeps its engine for
    /// `'static`, so [`Capped`] cannot carry what one pass has left.
    static PASS: RefCell<Option<Pass>> = const { RefCell::new(None) };
}

struct Pass {
    runtime: &'static dyn ScriptRuntime,
    left: u64,
    /// A load or a call was refused for want of fuel.
    stopped: bool,
    /// The throw that ended a call of several bars. The host answers one by
    /// loading again and running a bar a call, which the fuel may not cover,
    /// so the load gives the same throw back.
    thrown: Option<ScriptFault>,
}

fn stopped() -> bool {
    PASS.with_borrow(|pass| pass.as_ref().is_some_and(|pass| pass.stopped))
}

/// Takes `fuel` from the running pass and answers the engine to spend it on.
fn take(fuel: u64) -> Result<&'static dyn ScriptRuntime, ScriptFault> {
    PASS.with_borrow_mut(|pass| {
        let pass = pass.as_mut().ok_or(ScriptFault::OutOfFuel)?;
        if let Some(thrown) = &pass.thrown {
            return Err(thrown.clone());
        }
        match pass.left.checked_sub(fuel) {
            Some(left) if !pass.stopped => pass.left = left,
            _ => {
                pass.stopped = true;
                return Err(ScriptFault::OutOfFuel);
            }
        }
        Ok(pass.runtime)
    })
}

/// The running pass's engine, each load and call paid from what is left.
struct Capped;

impl ScriptRuntime for Capped {
    fn load(&self, source: &str, limits: ScriptLimits) -> Result<Box<dyn Script>, ScriptFault> {
        let script = take(limits.fuel)?.load(source, limits)?;
        Ok(Box::new(CappedScript(script)))
    }
}

struct CappedScript(Box<dyn Script>);

impl Script for CappedScript {
    /// A call of several bars gets one bar's fuel; any other gets what it
    /// asked for, so one bar is held to the limit it has on a chart.
    fn call(&mut self, hook: &str, input: &Value, fuel: u64) -> Result<Value, ScriptFault> {
        let several = input["bars"].as_array().is_some_and(|bars| bars.len() > 1);
        let fuel = if several { BAR_FUEL } else { fuel };
        take(fuel)?;
        let answer = self.0.call(hook, input, fuel);
        if let (true, Err(fault @ ScriptFault::Thrown { .. })) = (several, &answer) {
            PASS.with_borrow_mut(|pass| {
                if let Some(pass) = pass {
                    pass.thrown = Some(fault.clone());
                }
            });
        }
        answer
    }
}

#[cfg(test)]
#[path = "save_check_tests.rs"]
mod tests;
