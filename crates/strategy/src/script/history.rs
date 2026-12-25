//! A script's history on the loaded bars: the slots a fresh copy of it
//! fires on, armed on the first bar and judged by the live kernel.
//!
//! The copy is armed [`SignalAction::Alarm`] whatever the instance does: a
//! marker is where the signal fired, and a replay places nothing. The
//! replay runs in line ([`fired_slots`]) or on the job the script's engine
//! detaches ([`ReplayingHistory`]); both run the same loop, so they answer
//! the same slots.

use std::sync::Arc;

use quantick_engine::Bar;
use quantick_indicators::javascript::{Detached, Progress};
use quantick_trading::{Command, VenueEvent};
use rust_decimal::Decimal;

use super::compiled::{Script, ScriptFault};
use super::instance::{ArmSpec, ScriptInstance};
use super::placement::{ResolvedPlacement, ScriptPlacement};
use crate::SignalAction;
use crate::runner::StrategyPort;

/// One loaded bar as a history replay judges it.
#[derive(Debug, Clone)]
pub struct HistoryBar {
    pub bar: Bar,
    /// Its footprint POC.
    pub poc: Option<Decimal>,
    /// The placement resolved for this bar; `None` when it could not be
    /// read, which shuts the gates.
    pub placement: Option<(ResolvedPlacement, bool)>,
}

/// The slots of `bars` (slot zero first) a fresh copy of `script`, armed as
/// `spec` asks but alarm-only, fires on. A fault ends the replay: the slots
/// before it stand.
#[must_use]
pub fn fired_slots<D>(script: &Script, spec: ArmSpec<D>, bars: &[HistoryBar]) -> Vec<usize> {
    replay(script, spec.side_and_repeat(), bars, None)
}

/// A history replay in flight on the job the script's engine detaches.
/// Clones share the job; dropping the last one cancels it, and it stops
/// before its next bar.
#[derive(Debug, Clone)]
pub struct ReplayingHistory {
    job: Arc<Detached<Result<Vec<usize>, ScriptFault>>>,
    total: usize,
}

impl PartialEq for ReplayingHistory {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.job, &other.job)
    }
}

impl Eq for ReplayingHistory {}

impl ReplayingHistory {
    /// Start [`fired_slots`]'s replay off the caller's frame.
    #[must_use]
    pub fn start<D>(script: &Script, spec: ArmSpec<D>, bars: Vec<HistoryBar>) -> Self {
        let total = bars.len();
        let spec = spec.side_and_repeat();
        let copy = script.clone();
        let lost = || {
            Err(ScriptFault {
                line: None,
                code: "JS_HOST",
                message: "the history replay ended without an answer".to_owned(),
            })
        };
        let job = Detached::start(script.runtime, lost, move |progress| {
            let fired = replay(&copy, spec, &bars, Some(progress));
            (!progress.cancelled()).then_some(Ok(fired))
        });
        Self {
            job: Arc::new(job),
            total,
        }
    }

    /// The bars replayed so far.
    #[must_use]
    pub fn done(&self) -> usize {
        self.job.done()
    }

    /// The bars the replay runs.
    #[must_use]
    pub fn total(&self) -> usize {
        self.total
    }

    /// The fired slots, or why the replay gave none, once it is done;
    /// `None` until then. Answered once.
    #[must_use]
    pub fn take(&self) -> Option<Result<Vec<usize>, ScriptFault>> {
        self.job.take()
    }
}

impl<D> ArmSpec<D> {
    /// What a replay keeps of the spec: its side and repeat, alarm-only.
    /// The placement is resolved per bar by the caller.
    fn side_and_repeat(self) -> ArmSpec<()> {
        ArmSpec {
            side: self.side,
            placement: ScriptPlacement::Anywhere,
            action: SignalAction::Alarm,
            repeat: self.repeat,
        }
    }
}

/// The replay loop; it stops before loading the copy, or before a bar,
/// once `progress` is cancelled.
fn replay(
    script: &Script,
    spec: ArmSpec<()>,
    bars: &[HistoryBar],
    progress: Option<&Progress>,
) -> Vec<usize> {
    let mut fired = Vec::new();
    if progress.is_some_and(Progress::cancelled) {
        return fired;
    }
    let mut copy = ScriptInstance::arm(0, script, spec, Vec::new());
    for (slot, bar) in bars.iter().enumerate() {
        if progress.is_some_and(Progress::cancelled) {
            break;
        }
        let now_ms = u64::try_from(bar.bar.close_time).unwrap_or_default();
        let cue = copy.on_closed_bar(
            &bar.bar,
            bar.poc,
            bar.placement.as_ref(),
            &mut NoAccount,
            now_ms,
        );
        if cue.is_some() {
            fired.push(slot);
        }
        if let Some(progress) = progress {
            progress.advance(1);
        }
    }
    fired
}

/// The account a replayed copy judges against: always flat, and it takes
/// nothing. The copy is alarm-only, so nothing is ever offered.
struct NoAccount;

impl StrategyPort for NoAccount {
    fn apply(&mut self, _command: Command) -> Vec<VenueEvent> {
        Vec::new()
    }

    fn is_flat(&self) -> bool {
        true
    }
}
