//! `alerts.script.history` and the `alerts.script.fired` journal event: the
//! alarms indicator scripts raised, read from the alert runtime that keeps
//! them and journaled as the window delivers them.
use crate::call::{Call, CallCx, CallSpec, dock_call};
use quantick_control::error::ControlError;
use quantick_control::registry::RegistryError;
use quantick_control::wire::WireU64;
use quantick_control_host::journal::NewEvent;
use quantick_control_wire::alerts::MODULE_ID;
use quantick_control_wire::held::Invariant as _;
use quantick_control_wire::script_alarms::{
    self as wire, FIRED_EVENT_KIND, History, Input, ScriptAlarm,
};
use quantick_stores::script_alarms::{ScriptAlarmEntry, ScriptAlarmLog};

use crate::JournalAccess;
use crate::alerts::Alerts;
use crate::lend::Lend;
use crate::workspace_book::Journal;
use quantick_control_host::actions::ActionRegistry;

/// # Errors
/// The capability is already docked.
pub fn register<H, A>(registry: &mut ActionRegistry<H, A>) -> Result<(), RegistryError>
where
    H: Lend<Alerts> + ?Sized,
    A: JournalAccess,
{
    dock_call::<Input, H, A>(registry)
}

/// `alerts.script.history`: the kept alarms, or only those after a sequence.
impl<H: Lend<Alerts> + ?Sized> Call<H> for Input {
    type Input = Self;
    type Answer = History;
    const SPEC: CallSpec = CallSpec::traced(wire::HISTORY);

    fn run<A: JournalAccess>(
        input: Self,
        host: &mut H,
        _: &mut CallCx<'_, A>,
    ) -> Result<History, ControlError> {
        Ok(history(&host.lend().alert_runtime().script_alarms, &input))
    }
}

fn history(log: &ScriptAlarmLog, input: &wire::Input) -> History {
    History {
        alarms: log
            .after(input.after.map(WireU64::get))
            .map(ScriptAlarm::from)
            .collect(),
        last_sequence: WireU64::new(log.last_sequence()),
        oldest_sequence: WireU64::new(log.oldest_sequence()),
    }
}

/// Journal each delivered alarm as `alerts.script.fired` under the actor
/// `journal` names (a window with no journal journals nothing). Every alarm
/// is journaled as it arrives, whether or not the ring gate lets it sound.
/// Answers no toast, as the window's hand call expects notes: the window
/// toasts what [`ScriptAlarmLog::ring`] answers instead.
pub fn journal<A: JournalAccess>(
    journal: Journal<'_, A>,
    delivered: &[ScriptAlarmEntry],
) -> std::iter::Empty<String> {
    if let Some((access, actor)) = journal {
        for entry in delivered {
            let payload = serde_json::to_value(ScriptAlarm::from(entry))
                .invariant("a script alarm serializes");
            access.record_event(NewEvent::by(MODULE_ID, FIRED_EVENT_KIND, actor, payload));
        }
    }
    std::iter::empty()
}

#[cfg(test)]
#[path = "script_alarms_tests.rs"]
mod tests;
