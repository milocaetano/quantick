//! The step every consumer runs its armed instances through.
//!
//! The chart's paper trading and the backtest harness used to each carry
//! their own copy of the same loop — hand a print's venue events to every
//! instance, apply what it answers, then judge each closed bar and apply
//! that. Two copies of an ordering are two chances for it to drift, and the
//! ordering is the contract:
//!
//! 1. The account consumes the print first (the caller's half: the chart's
//!    paper account, the harness's simulator). Resting orders and brackets
//!    meet the print before any instance looks at it.
//! 2. [`deliver_print_events`] hands the events that print produced to
//!    **every** instance, in creation order. Whatever an instance answers —
//!    the self-protection close after a dropped bracket — is applied
//!    through the port at once and its events are echoed back to that same
//!    instance, once: applying such a command emits no events of its own
//!    (kernel contract), so one echo settles it.
//! 3. Only then does [`step_closed_bar`] judge each bar the print closed,
//!    instance by instance, applying each instance's commands through the
//!    port and echoing their events to it before the next instance reads
//!    the account.
//!
//! What stays with the caller is everything that is not this ordering: when
//! the account consumes the print, sweeping instances whose anchor died,
//! the forming-bar alarm, and whether the paper host keeps listening. The
//! runner touches the account only through [`StrategyPort`], so the chart
//! lends it the paper account and the harness its simulator.

use quantick_engine::Bar;
use quantick_trading::{Command, VenueEvent};
use rust_decimal::Decimal;

use crate::anchors::AnchoredInstance;
use crate::placement::Unresolved;
use crate::sound::Cue;
use crate::{ArmedStrategy, Placement};

/// The account as the runner reaches it: the one way a command gets out,
/// and the one question the flat gate asks.
pub trait StrategyPort {
    /// Apply `command` and answer with the venue events it produced, in
    /// order. They are echoed to the instance that issued the command.
    fn apply(&mut self, command: Command) -> Vec<VenueEvent>;

    /// Whether the account holds no position and nothing working — the
    /// kernel's flat gate, read fresh before each instance judges a bar.
    fn is_flat(&self) -> bool;

    /// The quantity the trader's ticket enters with now, for an instance
    /// sized by it; `None` when there is no ticket to read, which holds
    /// such an instance's entry.
    fn ticket_quantity(&self) -> Option<Decimal> {
        None
    }
}

/// One armed instance as the runner steps it: the anchor its region is
/// resolved by, the kernel's state machine, and the alarm that judges the
/// same close.
pub trait RunnerInstance {
    /// What the caller resolves a region from — the chart's drawing id;
    /// `()` for an instance whose region is fixed.
    type Anchor: Copy;

    /// The anchor this instance rides.
    fn anchor(&self) -> Self::Anchor;

    /// The kernel state machine.
    fn armed_mut(&mut self) -> &mut ArmedStrategy;

    /// Judge the bar that just closed for the alarm, after the kernel has.
    fn alarm_on_closed_bar(&mut self, now_ms: u64) -> Option<Cue>;

    /// Hear venue events, answering the commands they call for. Every event
    /// an instance hears comes through here; an instance that also tells its
    /// trigger about its own fills overrides it.
    fn on_venue_events(&mut self, events: &[VenueEvent]) -> Vec<Command> {
        self.armed_mut().on_sim_events(events)
    }
}

impl<K: Copy> RunnerInstance for AnchoredInstance<K> {
    type Anchor = K;

    fn anchor(&self) -> K {
        self.drawing
    }

    fn armed_mut(&mut self) -> &mut ArmedStrategy {
        &mut self.armed
    }

    fn alarm_on_closed_bar(&mut self, now_ms: u64) -> Option<Cue> {
        AnchoredInstance::alarm_on_closed_bar(self, now_ms)
    }
}

/// A bare kernel: no drawing to resolve, no alarm to sound — the backtest's
/// fixed-region instance.
impl RunnerInstance for ArmedStrategy {
    type Anchor = ();

    fn anchor(&self) {}

    fn armed_mut(&mut self) -> &mut ArmedStrategy {
        self
    }

    fn alarm_on_closed_bar(&mut self, _now_ms: u64) -> Option<Cue> {
        None
    }
}

/// The placement a bar is judged against, or an inactive stand-in that
/// admits nothing when none can be resolved.
///
/// A placement that cannot honestly be tested (hidden, off its series,
/// another market) holds fire but never starves the ruler: the trigger's
/// contract is every closed bar, so the gates shut instead of the feed.
#[must_use]
pub fn placement_or_hold<L: Placement>(resolved: Option<&(L, bool)>) -> (&dyn Placement, bool) {
    match resolved {
        Some((placement, active)) => (placement, *active),
        None => (&Unresolved, false),
    }
}

/// Apply `commands` through `port` in order, handing each one's events to
/// `hear` — the issuer's one echo. Applying a command an instance answered
/// with emits no events of its own (kernel contract), so the echo's own
/// answer is never applied: one echo settles it.
///
/// The single place a command reaches the account and its events come
/// back; every step below, and the backtest's reference strategies, go
/// through it.
pub fn apply_and_echo<P>(port: &mut P, commands: Vec<Command>, mut hear: impl FnMut(&[VenueEvent]))
where
    P: StrategyPort + ?Sized,
{
    for command in commands {
        let echoed = port.apply(command);
        hear(&echoed);
    }
}

/// Hand the events the account produced consuming one print to every
/// instance, applying each instance's answer through `port` and echoing
/// its events back to that instance once. Step 2 of the module contract.
pub fn deliver_print_events<I, P>(instances: &mut [I], events: &[VenueEvent], port: &mut P)
where
    I: RunnerInstance,
    P: StrategyPort + ?Sized,
{
    if events.is_empty() {
        return;
    }
    for instance in instances {
        let responses = instance.on_venue_events(events);
        apply_and_echo(port, responses, |echoed| {
            let _ = instance.on_venue_events(echoed);
        });
    }
}

/// Judge one closed bar with every instance, in creation order. Step 3 of
/// the module contract.
///
/// `placement_of` resolves an instance's anchor into the kernel's terms
/// for the bar that closed at `slot`; `None` falls back to
/// [`placement_or_hold`].
/// Each instance reads the flat gate after the previous one's commands
/// were applied, and hears its own commands' events before the next
/// instance judges. `now_ms` governs only the alarms; the answer is the
/// cues they raised.
#[must_use = "play the cues the closed bar raised"]
pub fn step_closed_bar<I, P, L>(
    instances: &mut [I],
    bar: &Bar,
    slot: usize,
    mut placement_of: impl FnMut(I::Anchor, usize) -> Option<(L, bool)>,
    port: &mut P,
    now_ms: u64,
) -> Vec<Cue>
where
    I: RunnerInstance,
    P: StrategyPort + ?Sized,
    L: Placement,
{
    let mut cues = Vec::new();
    for instance in instances {
        let resolved = placement_of(instance.anchor(), slot);
        let (placement, active) = placement_or_hold(resolved.as_ref());
        let flat = port.is_flat();
        let commands = instance
            .armed_mut()
            .on_closed_bar(bar, placement, active, flat);
        // The alarm judges the same bar, from the kernel's own reading of
        // it rather than from whether an order went out — a busy account
        // and a spent one shot silence the order, never the signal. Every
        // closed bar is offered, qualifying or not: a preview that failed
        // to hold is reported here, and this bar's repeat budget resets.
        cues.extend(instance.alarm_on_closed_bar(now_ms));
        apply_and_echo(port, commands, |echoed| {
            let _ = instance.on_venue_events(echoed);
        });
    }
    cues
}

#[cfg(test)]
#[path = "runner_tests.rs"]
mod runner_tests;
