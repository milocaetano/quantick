//! What a client does when a call that changes something did not answer: the
//! app's door onto the retry matrix.

use crate::app::ControlWindow;
use quantick_shell_runtime::control_hosting::docs;

use super::registry;

/// Render the retry matrix document, or say why the rows and the registry disagree.
pub(crate) fn retry_matrix_markdown() -> Result<String, impl std::fmt::Display> {
    docs::retry_matrix_markdown::<ControlWindow, registry::Lens>()
}

/// Whether a grant the gateway can hand out reaches `capability`.
#[cfg(test)]
pub(crate) fn reachable_by_a_grant(capability: &str) -> bool {
    docs::reachable_by_a_grant::<ControlWindow, registry::Lens>(capability)
}
