//! The window's tabs in the workspace arrangement.
use crate::shell::Tab;
use quantick_workspace::arrangement::Arrangement;

/// Sole physical tab order and runtime effects for the window's tabs.
pub(crate) type ArrangementHost = Arrangement<Tab>;
