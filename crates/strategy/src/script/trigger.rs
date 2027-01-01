//! [`ScriptTrigger`]: one loaded script judged on every closed bar.

use std::cell::RefCell;
use std::rc::Rc;

use quantick_engine::{Bar, Side};
use quantick_indicators::javascript::{Entry, WarmingUp};
use quantick_trading::Fill;
use rust_decimal::Decimal;

use super::compiled::{Script, ScriptFault};
use super::js::{JsRun, fault_of};
use crate::{Signal, Trigger, TriggerContext};

/// The stable refusal name of a trigger whose script failed: it judges
/// nothing more until the instance is armed again.
pub const SCRIPT_FAULT: &str = "script error";

/// The stable refusal name of a trigger still warming up: it judges no bar,
/// so it rings nothing and places nothing, until its warm-up is in.
pub const WARMING_UP: &str = "warming up";

/// What the last judged bar left.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Last {
    Nothing,
    Quiet,
    Fired(String),
}

/// The running script, shared between the trigger the kernel owns and the
/// instance that hands it each bar's footprint and reads its fault.
///
/// Shared because the kernel's port carries an engine [`Bar`] and nothing
/// else: the point of control a script reads as `poc` is pane data, so the
/// instance parks it here for the one bar about to be judged. The fault
/// travels back the same way, since the port's `&dyn Trigger` cannot be
/// asked for a type of its own.
///
/// [`Bar`]: quantick_engine::Bar
pub(crate) struct ScriptRun {
    /// `None` when the script could not start, its fault kept here.
    engine: Option<JsRun>,
    script: String,
    /// The side the instance hunts: when alerts or intents of both sides hold
    /// on one bar, this one wins, so neither instance is silenced by the
    /// other.
    hunted: Side,
    /// The footprint POC of the bar about to be judged, taken by it.
    pub(crate) poc: Option<Decimal>,
    pub(crate) fault: Option<ScriptFault>,
    last: Last,
    /// The warm-up in flight, and the bars that closed meanwhile.
    warming: Option<Warming>,
    /// The close time of the last bar the warm-up holds or keeps, until a
    /// later bar comes: a bar at or before it is in the warm-up already.
    warmed_through: Option<i64>,
    /// How many bars closed while it warmed up, and were warmed unjudged.
    caught_up: usize,
}

/// A warm-up in flight.
struct Warming {
    job: WarmingUp,
    /// The bars that closed since the arm, oldest first, with their POC.
    queued: Vec<(Bar, Option<Decimal>)>,
}

/// The trigger the kernel owns; its run is shared with the instance.
pub struct ScriptTrigger {
    run: Rc<RefCell<ScriptRun>>,
}

impl ScriptTrigger {
    /// A fresh run of `script` for an instance hunting `hunted`, and the
    /// handle the instance keeps on it.
    pub(crate) fn new(script: &Script, hunted: Side) -> (Self, Rc<RefCell<ScriptRun>>) {
        let (engine, fault) = match JsRun::start(script.runtime, script.source()) {
            Ok(run) => (Some(run), None),
            Err(fault) => (None, Some(fault)),
        };
        let run = Rc::new(RefCell::new(ScriptRun {
            engine,
            script: script.name().to_owned(),
            hunted,
            poc: None,
            fault,
            last: Last::Nothing,
            warming: None,
            warmed_through: None,
            caught_up: 0,
        }));
        (
            Self {
                run: Rc::clone(&run),
            },
            run,
        )
    }
}

impl ScriptRun {
    /// Forget what the last judged bar left, as a fresh arm has judged none.
    pub(crate) fn forget_last(&mut self) {
        self.last = Last::Nothing;
    }

    /// The `alert` text the last judged bar held, if one held.
    pub(crate) fn fired(&self) -> Option<&str> {
        match &self.last {
            Last::Fired(text) => Some(text),
            Last::Nothing | Last::Quiet => None,
        }
    }

    /// One of the instance's own fills, which a JavaScript script reads as
    /// its position and on the next closed bar in `fills`.
    pub(crate) fn on_fill(&mut self, fill: &Fill) {
        if let Some(run) = &mut self.engine {
            run.on_fill(fill);
        }
    }

    /// Start running `script` over `bars`, every bar closed before the arm,
    /// off the frame; [`Self::settle`] takes it in. No bars start nothing.
    pub(crate) fn start_warm_up(&mut self, script: &Script, bars: Vec<(Bar, Option<Decimal>)>) {
        let Some(run) = &self.engine else {
            return;
        };
        let Some((last, _)) = bars.last() else {
            return;
        };
        self.warmed_through = Some(last.close_time);
        let job = run.warm_up(script.runtime, script.source(), bars);
        self.warming = Some(Warming {
            job,
            queued: Vec::new(),
        });
    }

    /// The bars the warm-up has run and the bars it runs, while it runs.
    pub(crate) fn warming(&self) -> Option<(usize, usize)> {
        (self.warming.as_ref()).map(|warming| (warming.job.done(), warming.job.total()))
    }

    /// Whether `bar` is new to the script: a bar the warm-up holds is not.
    pub(crate) fn fresh(&mut self, bar: &Bar) -> bool {
        match self.warmed_through {
            Some(through) if bar.close_time <= through => false,
            Some(_) => {
                self.warmed_through = None;
                true
            }
            None => true,
        }
    }

    /// Keep `bar`, closed while warming up, for after the warm-up; whether
    /// it was kept.
    pub(crate) fn queue(&mut self, bar: &Bar, poc: Option<Decimal>) -> bool {
        let Some(warming) = &mut self.warming else {
            return false;
        };
        warming.queued.push((bar.clone(), poc));
        self.warmed_through = Some(bar.close_time);
        true
    }

    /// Stop the warm-up; its job ends after the call it is in.
    pub(crate) fn cancel_warm_up(&mut self) {
        self.warming = None;
        self.warmed_through = None;
    }

    /// Take a finished warm-up in, then warm the bars that closed meanwhile,
    /// in order; a fault is kept. Answers whether it still warms up.
    pub(crate) fn settle(&mut self) -> bool {
        let Some(warming) = &self.warming else {
            return false;
        };
        let Some(result) = warming.job.take() else {
            return true;
        };
        let queued = self.warming.take().map(|warming| warming.queued);
        let queued = queued.unwrap_or_default();
        match (result, &mut self.engine) {
            (Err(error), _) => self.fault = Some(fault_of(error)),
            (Ok(warmth), Some(run)) => {
                run.adopt(warmth);
                if let Err(fault) = run.warm(&queued) {
                    self.fault = Some(fault);
                }
            }
            (Ok(_), None) => {}
        }
        self.caught_up = queued.len();
        false
    }

    /// Run the script over one closed bar, answering the side of the signal
    /// that held and what it asks, if any: an entry of the hunted side first,
    /// then an alert of it.
    fn judge(&mut self, cx: &TriggerContext<'_>) -> Option<(Side, Entry)> {
        let poc = self.poc.take();
        self.caught_up = 0;
        if self.fault.is_some() {
            return None;
        }
        let held = match self.engine.as_mut()?.on_closed_bar(cx.bar, poc) {
            Ok(held) => held,
            Err(fault) => {
                self.fault = Some(fault);
                return None;
            }
        };
        let ours = || held.iter().filter(|intent| intent.side == self.hunted);
        let chosen = (ours().find(|intent| intent.entry != Entry::RingOnly))
            .or_else(|| ours().next())
            .or(held.first());
        self.last = match chosen {
            Some(intent) => Last::Fired(intent.text.clone()),
            None => Last::Quiet,
        };
        chosen.map(|intent| (intent.side, intent.entry))
    }
}

impl Trigger for ScriptTrigger {
    fn on_closed_bar(&mut self, cx: &TriggerContext<'_>) -> Option<Signal> {
        let (side, entry) = self.run.borrow_mut().judge(cx)?;
        // The close is what fired: the script judged the closed bar, and the
        // bar's range is the one projection an alarm-only instance has.
        Some(Signal {
            side,
            reference: cx.bar.close,
            projection: cx.bar.high - cx.bar.low,
            entry,
        })
    }

    fn status(&self) -> String {
        let run = self.run.borrow();
        if let Some(fault) = &run.fault {
            return format!("{}: {fault}", run.script);
        }
        if let Some((done, total)) = run.warming() {
            return format!(
                "{}: warming up, {done} of {total} bars; it rings and places nothing until then",
                run.script
            );
        }
        match &run.last {
            Last::Nothing if run.caught_up == 1 => format!(
                "{}: warmed up; 1 bar that closed meanwhile was run without being judged",
                run.script
            ),
            Last::Nothing if run.caught_up > 1 => format!(
                "{}: warmed up; {} bars that closed meanwhile were run without being judged",
                run.script, run.caught_up
            ),
            Last::Nothing => format!("{}: waiting for bars", run.script),
            Last::Quiet => format!("{}: no alert", run.script),
            Last::Fired(text) if text.is_empty() => format!("{}: fired", run.script),
            Last::Fired(text) => format!("{}: {text}", run.script),
        }
    }

    fn refusal(&self) -> Option<&'static str> {
        let run = self.run.borrow();
        if run.fault.is_some() {
            return Some(SCRIPT_FAULT);
        }
        if run.warming.is_some() {
            return Some(WARMING_UP);
        }
        match run.last {
            Last::Nothing => Some("no bars judged yet"),
            Last::Quiet => Some("no alert held on this bar"),
            Last::Fired(_) => None,
        }
    }

    /// The series was rebuilt: the script starts over. A fault stays — the
    /// instance it disarmed is re-armed by a new arm, not by a reset.
    fn reset(&mut self) {
        let mut run = self.run.borrow_mut();
        if let Some(js) = &mut run.engine {
            js.reset();
        }
        run.poc = None;
        run.last = Last::Nothing;
        // What the warm-up ran is not on the rebuilt series.
        run.cancel_warm_up();
    }
}
