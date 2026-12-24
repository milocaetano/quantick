//! [`ScriptTrigger`]: one loaded script judged on every closed bar.

use std::cell::RefCell;
use std::rc::Rc;

use quantick_engine::{Bar, Side};
use quantick_trading::Fill;
use rust_decimal::Decimal;

use super::compiled::{Script, ScriptFault};
use super::js::JsRun;
use crate::{Signal, Trigger, TriggerContext};

/// The stable refusal name of a trigger whose script failed: it judges
/// nothing more until the instance is armed again.
pub const SCRIPT_FAULT: &str = "script error";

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

    /// Run the script over every bar closed before the arm; a fault is kept.
    pub(crate) fn warm(&mut self, bars: &[(Bar, Option<Decimal>)]) {
        if let Some(run) = &mut self.engine
            && let Err(fault) = run.warm(bars)
        {
            self.fault = Some(fault);
        }
    }

    /// Run the script over one closed bar, answering the side of the alert
    /// or intent that held, if any.
    fn judge(&mut self, cx: &TriggerContext<'_>) -> Option<Side> {
        let poc = self.poc.take();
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
        let chosen = (held.iter().find(|intent| intent.side == self.hunted)).or(held.first());
        self.last = match chosen {
            Some(intent) => Last::Fired(intent.text.clone()),
            None => Last::Quiet,
        };
        chosen.map(|intent| intent.side)
    }
}

impl Trigger for ScriptTrigger {
    fn on_closed_bar(&mut self, cx: &TriggerContext<'_>) -> Option<Signal> {
        let side = self.run.borrow_mut().judge(cx)?;
        // The close is what fired: the script judged the closed bar, and the
        // bar's range is the one projection an alarm-only instance has.
        Some(Signal {
            side,
            reference: cx.bar.close,
            projection: cx.bar.high - cx.bar.low,
        })
    }

    fn status(&self) -> String {
        let run = self.run.borrow();
        if let Some(fault) = &run.fault {
            return format!("{}: {fault}", run.script);
        }
        match &run.last {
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
    }
}
