//! The action registry binds the shared control families to this application
//! for named, attributed calls that change session state.
//!
//! Plan §2.2 and `CLAUDE.md`'s *Operable without a hand*: a capability a trader does
//! exists as a named call with an actor in its signature, not only inside a
//! click handler. The UI hotkey, the `QUANTICK_CONTROL_MARK` hook, a
//! deterministic test and an authorized agent all arrive at the same handler
//! through [`ActionRegistry`]. The gateway keeps every action here
//! unavailable to remote observer clients: an action's permissions are not in
//! the observer ceiling, so a remote invocation is refused before dispatch.

pub(crate) use quantick_control_handlers::wire::attention::*;

use quantick_control::registry::RegistryError;

use crate::app::ControlWindow;

use super::gateway::ControlAccess;

/// The registry over this application: the headless registry in
/// `quantick_control_host::actions` with the window as its host, which every
/// family docks into.
pub(crate) type ActionRegistry =
    quantick_control_host::actions::ActionRegistry<ControlWindow, ControlAccess>;

/// The actions every instance registers: the standard set, with
/// `strategy.describe.*` available only when the host says so.
pub(crate) fn standard_actions(strategy_describe: bool) -> Result<ActionRegistry, RegistryError> {
    quantick_control_handlers::standard::standard_actions(strategy_describe)
}
