//! One script armed on one placement: alarm-only, or placing paper orders
//! through the kernel's armed path.

use std::cell::RefCell;
use std::rc::Rc;

use quantick_engine::{Bar, Side};
use quantick_indicators::{FiredAlert, ScriptAlarm};
use quantick_trading::{Command, FillRole, VenueEvent};
use rust_decimal::Decimal;

use super::compiled::{Script, ScriptFault};
use super::placement::{ResolvedPlacement, ScriptPlacement};
use super::trigger::{ScriptRun, ScriptTrigger};
use crate::runner::{self, RunnerInstance, StrategyPort};
use crate::sound::Cue;
use crate::{
    AlarmParams, ArmedState, ArmedStrategy, BreakPolicy, DisarmReason, Execution, OrderQuantity,
    PriceBracket, Rearm, RepeatPolicy, SignalAction, SignalAlarm, StrategyParams,
};

/// Whether an instance is still listening, and if not, why.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ScriptState {
    Watching,
    /// Armed, running its warm-up off the frame: `done` of `total` bars. It
    /// judges no bar until then, so it rings nothing and places nothing.
    WarmingUp {
        done: usize,
        total: usize,
    },
    /// Stopped for good: `line N: <CODE> <message>` when its script failed,
    /// the reason it was halted, or the kernel's disarm label.
    Disarmed {
        reason: String,
    },
}

/// Everything an arm asks of one script instance. Callers carry it whole, so
/// a new arm field touches this struct and [`ScriptInstance::arm`], plus
/// any reading or wire call that shows it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ArmSpec<D> {
    /// The side it hunts.
    pub side: Side,
    pub placement: ScriptPlacement<D>,
    pub action: SignalAction,
    /// How often it may ring.
    pub repeat: RepeatPolicy,
}

impl<D> ArmSpec<D> {
    /// An alarm hunting `side` anywhere, ringing once per bar.
    #[must_use]
    pub fn alarm(side: Side) -> Self {
        Self {
            side,
            placement: ScriptPlacement::Anywhere,
            action: SignalAction::Alarm,
            repeat: RepeatPolicy::OncePerBar,
        }
    }
}

/// One script armed on one placement: the kernel's state machine judging the
/// script's signals, the alarm that rings on what it judged, and — for a
/// [`SignalAction::Order`] — the paper order the kernel places.
pub struct ScriptInstance<D> {
    /// Stable for the session: what a caller lists and disarms it by.
    pub id: u64,
    /// The library file the script was loaded from.
    pub script: String,
    spec: ArmSpec<D>,
    armed: ArmedStrategy,
    run: Rc<RefCell<ScriptRun>>,
    alarm: SignalAlarm,
    /// The close time of the bar being judged: the alarm's cooldown counts
    /// market time, never the caller's clock.
    close_ms: u64,
    cue: Cue,
    /// Why the instance was stopped from outside the kernel — its region's
    /// drawing removed — which no [`DisarmReason`] names.
    halted: Option<&'static str>,
}

impl<D> std::fmt::Debug for ScriptInstance<D> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ScriptInstance")
            .field("id", &self.id)
            .field("script", &self.script)
            .field("action", &self.spec.action)
            .field("armed", &self.armed)
            .finish_non_exhaustive()
    }
}

impl<D: Copy> ScriptInstance<D> {
    /// Arm `script` as `spec` asks, its run warmed on `warmup` — every closed
    /// bar the chart's copy of it has run over, with its footprint POC, oldest
    /// first; they ring and place nothing. A script that fails while warming
    /// is disarmed, with the reason.
    ///
    /// The warm-up runs on the job the script's engine detaches, so the arm
    /// returns at once, warming up unless the engine ran it in line. Bars
    /// that close meanwhile are kept and warmed after it, unjudged; the
    /// instance judges from the first bar after them.
    ///
    /// An order sized by the ticket places nothing until
    /// [`Self::refresh_ticket`] tells it the ticket's quantity.
    #[must_use]
    pub fn arm(
        id: u64,
        script: &Script,
        spec: ArmSpec<D>,
        warmup: Vec<(Bar, Option<Decimal>)>,
    ) -> Self {
        let (trigger, run) = ScriptTrigger::new(script, spec.side);
        let (execution, quantity, bracket) = kernel_terms(spec.action, None);
        let params = StrategyParams {
            side: spec.side,
            quantity,
            tp_mult: Decimal::ZERO,
            sl_mult: Decimal::ZERO,
            bracket,
            // A script rides no drawing to be re-armed from: every
            // qualifying close on a flat account may fire.
            rearm: Rearm::Auto,
            on_break: BreakPolicy::Ignore,
            execution,
        };
        let armed = ArmedStrategy::new(params, Box::new(trigger));
        run.borrow_mut().start_warm_up(script, warmup);
        let mut instance = Self {
            id,
            script: script.name().to_owned(),
            spec,
            armed,
            run,
            alarm: SignalAlarm::new(AlarmParams {
                repeat: spec.repeat,
                ..AlarmParams::default()
            }),
            close_ms: 0,
            cue: Cue::default(),
            halted: None,
        };
        instance.catch_up();
        instance
    }

    /// Take a finished warm-up in, and the bars that closed meanwhile. The
    /// consumer calls it before each pane's bars; a closed bar calls it too.
    pub fn catch_up(&mut self) {
        let mut run = self.run.borrow_mut();
        if self.halted.is_some() || matches!(self.armed.state(), ArmedState::Disarmed { .. }) {
            run.cancel_warm_up();
        } else {
            run.settle();
        }
    }

    /// Whether `bar` is the instance's to hear now: `false` for a bar its
    /// warm-up holds, or one kept for after it.
    fn hears(&mut self, bar: &Bar, poc: Option<Decimal>) -> bool {
        self.catch_up();
        let mut run = self.run.borrow_mut();
        run.fresh(bar) && !run.queue(bar, poc)
    }

    /// What it was armed with, its action as it stands now: arming it again
    /// takes this whole.
    #[must_use]
    pub fn spec(&self) -> ArmSpec<D> {
        self.spec
    }

    #[must_use]
    pub fn side(&self) -> Side {
        self.spec.side
    }

    #[must_use]
    pub fn action(&self) -> SignalAction {
        self.spec.action
    }

    #[must_use]
    pub fn places_orders(&self) -> bool {
        matches!(self.spec.action, SignalAction::Order(_))
    }

    /// Whether an order it placed is still live: an entry awaiting its
    /// fill, or the position it opened.
    #[must_use]
    pub fn trading(&self) -> bool {
        matches!(
            self.armed.state(),
            ArmedState::Fired { .. } | ArmedState::InPosition
        )
    }

    /// Do `action` from the next closed bar on. A live order or position
    /// keeps its course; an order sized by the ticket waits for
    /// [`Self::refresh_ticket`].
    pub fn set_action(&mut self, action: SignalAction) {
        self.spec.action = action;
        let (execution, quantity, bracket) = kernel_terms(action, None);
        self.armed.set_execution(execution, quantity, bracket);
    }

    /// Size the next order by the ticket's `quantity` — `None` when the
    /// ticket cannot say, which holds the entry. Only an order sized by the
    /// ticket listens; the consumer calls it before each closed bar.
    pub fn refresh_ticket(&mut self, quantity: Option<Decimal>) {
        if let SignalAction::Order(order) = self.spec.action
            && order.quantity == OrderQuantity::Ticket
        {
            let (execution, quantity, bracket) = kernel_terms(self.spec.action, quantity);
            self.armed.set_execution(execution, quantity, bracket);
        }
    }

    /// The ring of `bar`, the last bar judged, as the alert history records
    /// it: the script's name and its `alert` text. Tag 0 until the caller
    /// tags it with the pane's market; `None` when nothing held.
    #[must_use]
    pub fn ring(&self, bar: &Bar) -> Option<ScriptAlarm> {
        let run = self.run.borrow();
        let text = run.fired()?;
        let title = if text.is_empty() { "fired" } else { text };
        Some(ScriptAlarm {
            tag: 0,
            indicator: self.script.clone(),
            bar_close_ms: bar.close_time,
            alert: FiredAlert {
                title: title.to_owned(),
                message: title.to_owned(),
            },
        })
    }

    /// The kernel instance, for its badge line and refusals.
    #[must_use]
    pub fn armed(&self) -> &ArmedStrategy {
        &self.armed
    }

    #[must_use]
    pub fn fault(&self) -> Option<ScriptFault> {
        self.run.borrow().fault.clone()
    }

    #[must_use]
    pub fn state(&self) -> ScriptState {
        if let Some(fault) = self.fault() {
            return ScriptState::Disarmed {
                reason: fault.to_string(),
            };
        }
        if let Some(reason) = self.halted {
            return ScriptState::Disarmed {
                reason: reason.to_owned(),
            };
        }
        if let ArmedState::Disarmed { reason } = self.armed.state() {
            return ScriptState::Disarmed {
                reason: reason.label().to_owned(),
            };
        }
        match self.run.borrow().warming() {
            Some((done, total)) => ScriptState::WarmingUp { done, total },
            None => ScriptState::Watching,
        }
    }

    /// Whether the instance still judges bars, or will once warmed up.
    /// Asked per print, so it formats nothing.
    #[must_use]
    pub fn watching(&self) -> bool {
        self.halted.is_none()
            && self.run.borrow().fault.is_none()
            && !matches!(self.armed.state(), ArmedState::Disarmed { .. })
    }

    /// Feed a closed bar nobody heard live — a refilled hole — to the script
    /// only: it rings nothing and judges no gate, so the script's history
    /// stays the one the chart's copy of it computed.
    pub fn warm(&mut self, bar: &Bar, poc: Option<Decimal>) {
        if !self.watching() || !self.hears(bar, poc) {
            return;
        }
        self.run.borrow_mut().poc = poc;
        self.armed.warm(std::slice::from_ref(bar));
        self.run.borrow_mut().forget_last();
    }

    /// Stop listening for `reason`, answering what the account is owed: the
    /// cancel of an entry still pending. A live position stays the trader's.
    #[must_use = "apply the returned cleanup commands to the account"]
    pub fn disarm(&mut self, reason: DisarmReason) -> Vec<Command> {
        self.run.borrow_mut().cancel_warm_up();
        self.alarm.reset();
        self.armed.disarm(reason)
    }

    /// Stop listening for a reason outside the kernel's; the first one
    /// stands. Answers what the account is owed, as [`Self::disarm`] does.
    #[must_use = "apply the returned cleanup commands to the account"]
    pub fn halt(&mut self, reason: &'static str) -> Vec<Command> {
        if self.halted.is_some() {
            return Vec::new();
        }
        self.halted = Some(reason);
        self.run.borrow_mut().cancel_warm_up();
        self.alarm.reset();
        self.armed.disarm(DisarmReason::User)
    }

    /// Judge the bar that just closed, whose footprint POC was `poc`, against
    /// `resolved` (the placement for this bar, `None` when it could not be
    /// read: the gates shut and the script still runs), through the runner
    /// every armed instance steps by: an order goes out through `port`, and
    /// its events come back to this instance. Answers the sound to play when
    /// the alarm rang. While it warms up the bar is kept for after the
    /// warm-up, and nothing is judged.
    pub fn on_closed_bar<P: StrategyPort + ?Sized>(
        &mut self,
        bar: &Bar,
        poc: Option<Decimal>,
        resolved: Option<&(ResolvedPlacement, bool)>,
        port: &mut P,
        now_ms: u64,
    ) -> Option<Cue> {
        if !self.watching() || !self.hears(bar, poc) {
            return None;
        }
        self.run.borrow_mut().poc = poc;
        self.close_ms = u64::try_from(bar.close_time).unwrap_or_default();
        let cues = runner::step_closed_bar(
            std::slice::from_mut(self),
            bar,
            0,
            |(), _| resolved.copied(),
            port,
            now_ms,
        );
        cues.into_iter().next()
    }
}

/// The kernel's terms for `action`; an order sized by the ticket takes
/// `ticket`, and zero — which holds — when that is unknown. An order given
/// neither stop nor gain leaves the bracket to what its entries state.
fn kernel_terms(
    action: SignalAction,
    ticket: Option<Decimal>,
) -> (Execution, Decimal, Option<PriceBracket>) {
    match action {
        SignalAction::Alarm => (Execution::AlarmOnly, Decimal::ONE, None),
        SignalAction::Order(order) => {
            let quantity = match order.quantity {
                OrderQuantity::Fixed(quantity) => quantity,
                OrderQuantity::Ticket => ticket.unwrap_or(Decimal::ZERO),
            };
            let stated = order.stop.is_zero() && order.gain.is_zero();
            let bracket = (!stated).then(|| order.bracket());
            (Execution::Paper, quantity, bracket)
        }
    }
}

/// A script instance as the runner steps it. Its placement is resolved by
/// the caller for each bar, so it rides no anchor of its own.
impl<D> RunnerInstance for ScriptInstance<D> {
    type Anchor = ();

    fn anchor(&self) {}

    fn armed_mut(&mut self) -> &mut ArmedStrategy {
        &mut self.armed
    }

    /// The kernel hears the events first; then each fill of this instance's
    /// own entry, or of the position it opened, reaches the script.
    fn on_venue_events(&mut self, events: &[VenueEvent]) -> Vec<Command> {
        let mut entry = match self.armed.state() {
            ArmedState::Fired {
                order_id: Some(id), ..
            } => Some(*id),
            _ => None,
        };
        let mut holding = matches!(self.armed.state(), ArmedState::InPosition);
        let commands = self.armed.on_sim_events(events);
        for event in events {
            let VenueEvent::Filled(fill) = event else {
                continue;
            };
            let own = match fill.role {
                FillRole::Entry(id) => entry == Some(id),
                FillRole::StopLoss | FillRole::TakeProfit | FillRole::Close | FillRole::Reset => {
                    holding
                }
            };
            if !own {
                continue;
            }
            if let FillRole::Entry(_) = fill.role {
                (entry, holding) = (None, true);
            }
            self.run.borrow_mut().on_fill(fill);
        }
        commands
    }

    /// The alarm judges the close the kernel just judged, at that bar's
    /// close time; a script that failed on it rings nothing.
    fn alarm_on_closed_bar(&mut self, _now_ms: u64) -> Option<Cue> {
        if self.run.borrow().fault.is_some() {
            self.alarm.reset();
            return None;
        }
        let qualifies = self.armed.last_close_opportunity().is_some();
        let event = self.alarm.on_closed(qualifies, self.close_ms)?;
        event.sounds().then_some(self.cue)
    }
}
