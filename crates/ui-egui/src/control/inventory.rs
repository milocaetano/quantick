//! The capability inventory, rendered on demand from the registry rather than
//! written beside it.

use crate::app::ControlWindow;
use quantick_shell_runtime::control_hosting::docs;

use super::registry;

/// Render the capability inventory document.
pub(crate) fn capability_inventory_markdown() -> Result<String, impl std::fmt::Display> {
    docs::capability_inventory_markdown::<ControlWindow, registry::Lens>()
}

#[cfg(test)]
#[path = "inventory_tests.rs"]
mod inventory_tests;
