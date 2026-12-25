//! The JavaScript scripts a tab arms on its panes — ringing, or placing
//! paper orders — in plain words and numbers. A `.js` library file runs on
//! the engine the shell lends ([`ScriptRuntime`]); any other is refused.
//!
//! The kernel types live in `quantick-strategy`, including its `script`
//! module; this module owns the instances a tab arms, so a call
//! arms, lists and disarms through here, as [`crate::strategy_reading`] reads
//! the drawn instances. Each instance rides
//! one pane — the bars it judges are that pane's closes — and is evaluated
//! with the pane's other strategies ([`TabStrategies::evaluate`]).

use crate::error::SessionError;
use quantick_engine::{Bar, Side};
use quantick_strategy::runner::StrategyPort;
pub use quantick_strategy::script::ArmSpec;
pub use quantick_strategy::script::{NOT_JAVASCRIPT, ScriptPlacement};
use quantick_strategy::script::{Script, ScriptInstance, ScriptState};
pub use quantick_strategy::script_runtime::ScriptRuntime;
pub use quantick_strategy::{OrderQuantity, RepeatPolicy, SignalAction, SignalOrder};
use quantick_trading::{Command, VenueEvent};
use rust_decimal::Decimal;

use crate::strategies::TabStrategies;

/// One arm: which script, read by the caller from its library, on which
/// pane, armed as `spec` asks.
#[derive(Clone, Copy)]
pub struct ScriptArm<'a, D> {
    pub pane_id: u64,
    /// The script's file name in the library: only a `.js` one arms.
    pub script: &'a str,
    pub source: &'a str,
    /// The engine the script runs on; `None` refuses it.
    pub runtime: Option<&'static dyn ScriptRuntime>,
    pub spec: ArmSpec<D>,
}

/// One armed script as a caller reads it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScriptReading<D> {
    /// Stable for the tab's life: what a disarm names.
    pub id: u64,
    pub pane_id: u64,
    pub script: String,
    pub side: Side,
    pub place: ScriptPlacement<D>,
    pub action: SignalAction,
    pub repeat: RepeatPolicy,
    /// Why it stopped — `line N: <CODE> <message>` for a script that failed,
    /// else the disarm reason; `None` while it watches.
    pub disarm_reason: Option<String>,
    /// Whether it is still running its warm-up, judging nothing yet: its
    /// `status` says how far it got.
    pub warming_up: bool,
    /// The kernel's badge line: what the last bar did.
    pub status: String,
}

impl<D: Copy> ScriptReading<D> {
    fn of(pane_id: u64, instance: &ScriptInstance<D>) -> Self {
        let spec = instance.spec();
        Self {
            id: instance.id,
            pane_id,
            script: instance.script.clone(),
            side: spec.side,
            place: spec.placement,
            action: spec.action,
            repeat: spec.repeat,
            disarm_reason: match instance.state() {
                ScriptState::Watching | ScriptState::WarmingUp { .. } => None,
                ScriptState::Disarmed { reason } => Some(reason),
            },
            warming_up: matches!(instance.state(), ScriptState::WarmingUp { .. }),
            status: instance.armed().status_line(),
        }
    }
}

impl<D: Copy + PartialEq> TabStrategies<D> {
    /// Load `request.source` and arm it on `request.pane_id` as
    /// `request.spec` asks, warmed on `warmup()` — every closed bar the chart
    /// shows, with its footprint POC, oldest first, so `cvd` and the carried
    /// `ta.*` values read as the chart's. The warm-up runs off the frame:
    /// the reading says it is warming up until it is in. A script that fails
    /// while warming is disarmed, and its reading says why.
    ///
    /// # Errors
    ///
    /// The sentence the caller reads: an order with no size or a negative
    /// distance, a file that is not `.js`, a script that does not load, or
    /// an alarm asked to place orders.
    pub fn arm_script(
        &mut self,
        request: ScriptArm<'_, D>,
        warmup: impl FnOnce() -> Vec<(Bar, Option<Decimal>)>,
    ) -> Result<ScriptReading<D>, SessionError> {
        let (name, spec) = (request.script, request.spec);
        action_refusal(spec.action)
            .map_err(|refusal| SessionError::arm(format!("`{name}` cannot be armed: {refusal}")))?;
        let script = Script::open(name, request.source, request.runtime)
            .map_err(|refusal| SessionError::arm(format!("`{name}` cannot be armed: {refusal}")))?;
        alarm_refusal(&script, spec.action)?;
        let instance = ScriptInstance::arm(self.next_script_id, &script, spec, warmup());
        Ok(self.publish_script(request.pane_id, instance, script))
    }

    /// Number `instance`, put it on chart `pane_id` and record its compiled
    /// `script` in the desk, so every published script can be read, duplicated
    /// and saved there.
    pub(crate) fn publish_script(
        &mut self,
        pane_id: u64,
        mut instance: ScriptInstance<D>,
        script: Script,
    ) -> ScriptReading<D> {
        instance.id = self.next_script_id;
        self.next_script_id += 1;
        let reading = ScriptReading::of(pane_id, &instance);
        self.pane_mut(pane_id).scripts.push(instance);
        self.desk.record_script(reading.id, script);
        reading
    }

    /// Disarm and remove script instance `id`, answering it as it stood once
    /// disarmed; `None` when no pane holds it. A pending entry's cancel is
    /// queued with the pane's cleanup; an open position stays the trader's.
    pub fn disarm_script(&mut self, id: u64) -> Option<ScriptReading<D>> {
        let removed = self.panes_mut().find_map(|(pane_id, pane)| {
            let at = pane.scripts.iter().position(|script| script.id == id)?;
            let instance = pane.remove_script_at(at);
            Some(ScriptReading::of(pane_id, &instance))
        });
        self.desk.forget_script(id);
        removed
    }

    /// Take in every warm-up that finished off the frame, so a reading made
    /// between prints says where each script stands.
    pub fn catch_up_scripts(&mut self) {
        for (_, pane) in self.panes_mut() {
            for script in &mut pane.scripts {
                script.catch_up();
            }
        }
    }

    /// Every armed script, panes in id order, each pane's in arming order.
    #[must_use]
    pub fn script_readings(&self) -> Vec<ScriptReading<D>> {
        self.panes()
            .flat_map(|(pane_id, pane)| {
                (pane.scripts.iter()).map(move |script| ScriptReading::of(pane_id, script))
            })
            .collect()
    }
}

/// Why `action` cannot be armed: an order of no size, or a stop or gain
/// below zero, which would read as a leg and place none.
pub(crate) fn action_refusal(action: SignalAction) -> Result<(), &'static str> {
    let SignalAction::Order(order) = action else {
        return Ok(());
    };
    if let OrderQuantity::Fixed(quantity) = order.quantity
        && quantity <= Decimal::ZERO
    {
        return Err("an order's fixed quantity must be above zero");
    }
    if order.stop < Decimal::ZERO || order.gain < Decimal::ZERO {
        return Err("stop and gain are distances from the entry: zero for no leg, never below");
    }
    Ok(())
}

/// Why `script` cannot do `action`: an alarm returns no order intent, so it
/// is never armed to place orders.
pub(crate) fn alarm_refusal(script: &Script, action: SignalAction) -> Result<(), SessionError> {
    if script.rings_only() && matches!(action, SignalAction::Order(_)) {
        return Err(SessionError::arm(format!(
            "`{}` is an alarm script: it rings and places no orders",
            script.title()
        )));
    }
    Ok(())
}

/// The account a replayed copy of a script judges against: always flat, and
/// it takes nothing. The copies arm [`SignalAction::Alarm`], so nothing is
/// ever offered.
pub(crate) struct NoAccount;

impl StrategyPort for NoAccount {
    fn apply(&mut self, _command: Command) -> Vec<VenueEvent> {
        Vec::new()
    }

    fn is_flat(&self) -> bool {
        true
    }
}
