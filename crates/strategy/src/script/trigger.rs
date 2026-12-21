//! [`ScriptTrigger`]: one loaded script, Pine or JavaScript, judged on every
//! closed bar.

use std::cell::RefCell;
use std::rc::Rc;

use quantick_engine::Side;
use quantick_indicators::{Ctx, FootprintBar, Indicator, IndicatorBar};
use quantick_pine::ScriptIndicator;
use quantick_trading::Fill;
use rust_decimal::Decimal;

use super::compiled::{Body, Script, ScriptFault};
use super::js::{Intent, JsRun};
use crate::{Signal, Trigger, TriggerContext};

/// How many closed bars re-warm a script at arm time: the deepest history a
/// script may read through a dynamic offset (`MAX_BARS_BACK_CAP`), so its
/// series and kernels stand where a chart that loaded those bars has them.
pub const WARMUP_BARS: usize = quantick_pine::compile::MAX_BARS_BACK_CAP;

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
    engine: Engine,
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

/// What runs the script: a Pine indicator, or a JavaScript run (`None` when
/// the script could not start, its fault kept on the run).
enum Engine {
    Pine {
        indicator: Box<ScriptIndicator>,
        sides: Vec<(String, Side)>,
        /// The host-maintained cumulative delta, one value per bar judged.
        cvd: Vec<f64>,
    },
    Js(Option<JsRun>),
}

/// The trigger the kernel owns; its run is shared with the instance.
pub struct ScriptTrigger {
    run: Rc<RefCell<ScriptRun>>,
}

impl ScriptTrigger {
    /// A fresh run of `script` for an instance hunting `hunted`, and the
    /// handle the instance keeps on it.
    pub(crate) fn new(script: &Script, hunted: Side) -> (Self, Rc<RefCell<ScriptRun>>) {
        let (engine, fault) = match script.body() {
            Body::Pine { compiled, sides } => {
                let engine = Engine::Pine {
                    indicator: Box::new(ScriptIndicator::new(
                        compiled.as_ref().clone(),
                        script.source(),
                    )),
                    sides: sides.clone(),
                    cvd: Vec::new(),
                };
                (engine, None)
            }
            Body::Js(declared) => match JsRun::start(declared, script.source()) {
                Ok(run) => (Engine::Js(Some(run)), None),
                Err(fault) => (Engine::Js(None), Some(fault)),
            },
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

    /// The closed bars before the judged one the script reads.
    fn history_bars(&self) -> usize {
        match &self.engine {
            Engine::Js(Some(run)) => run.history_bars(),
            Engine::Pine { .. } | Engine::Js(None) => 0,
        }
    }

    /// One of the instance's own fills, for a JavaScript script's `onFill`.
    pub(crate) fn on_fill(&mut self, fill: &Fill) {
        if self.fault.is_some() {
            return;
        }
        if let Engine::Js(Some(run)) = &mut self.engine
            && let Err(fault) = run.on_fill(fill)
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
        let held = match &mut self.engine {
            Engine::Pine {
                indicator,
                sides,
                cvd,
            } => pine_alerts(indicator, sides, cvd, cx, poc),
            Engine::Js(Some(run)) => run.on_closed_bar(cx.bar, cx.history, poc).map_err(Some),
            Engine::Js(None) => return None,
        };
        let held = match held {
            Ok(held) => held,
            Err(fault) => {
                self.fault = fault;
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

/// Run a Pine script over one closed bar: each alert that held, in order,
/// with the side its title names, or the fault the failed run left.
fn pine_alerts(
    indicator: &mut ScriptIndicator,
    sides: &[(String, Side)],
    cvd: &mut Vec<f64>,
    cx: &TriggerContext<'_>,
    poc: Option<Decimal>,
) -> Result<Vec<Intent>, Option<ScriptFault>> {
    let bar = IndicatorBar::from(&FootprintBar {
        bar: cx.bar.clone(),
        poc,
    });
    cvd.push(cvd.last().copied().unwrap_or(0.0) + bar.delta());
    let mut ctx = Ctx {
        bar_index: cvd.len() - 1,
        cvd,
    };
    if indicator.on_close(&bar, &mut ctx).is_err() {
        // A failed commit run always leaves its fault behind.
        return Err(indicator.runtime_fault().map(ScriptFault::runtime));
    }
    let side_of = |title: &str| {
        (sides.iter())
            .find(|(known, _)| known == title)
            .map(|(_, side)| *side)
    };
    Ok((indicator.take_fired_alerts().iter())
        .filter_map(|alert| {
            Some(Intent {
                side: side_of(&alert.title)?,
                text: alert.title.clone(),
            })
        })
        .collect())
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

    fn history_bars(&self) -> usize {
        self.run.borrow().history_bars()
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
        match &mut run.engine {
            Engine::Pine { indicator, cvd, .. } => {
                indicator.reset();
                cvd.clear();
            }
            Engine::Js(Some(js)) => js.reset(),
            Engine::Js(None) => {}
        }
        run.poc = None;
        run.last = Last::Nothing;
    }

    fn warmup_bars(&self) -> usize {
        WARMUP_BARS
    }
}
