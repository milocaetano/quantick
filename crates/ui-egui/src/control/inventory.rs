//! The capability inventory, rendered on demand from the registry rather than
//! written beside it.
//!
//! [`capability_inventory_markdown`] walks the same
//! [`ObserverContract`](super::registry::ObserverContract) the gateway serves
//! and renders every registered capability with the four facts a caller needs
//! before it can invoke one: the identifier, the version it must ask for, the
//! module that owns it, and the permissions the connection must hold.
//! `quantick-app --dump-capability-inventory` prints it; nothing commits it, so
//! it cannot drift from the registry.

use super::registry::{self, ObserverContract};
use quantick_control_handlers::standard::ContractError;

/// Render the capability inventory document.
pub(crate) fn capability_inventory_markdown() -> Result<String, ContractError> {
    Ok(quantick_control_handlers::standard::capability_inventory_markdown(&standard_contract()?))
}

/// The contract the gateway serves, built offline for a generator.
///
/// Shared with [`super::retry_matrix`], which renders the same registry from a
/// different angle; two generators each assembling their own contract would be
/// two answers to "which registry is this document about?".
pub(crate) fn standard_contract() -> Result<ObserverContract, ContractError> {
    quantick_control_handlers::standard::standard_contract::<_, _, registry::Lens>(
        std::sync::Arc::new(quantick_shell_runtime::control_hosting::SystemClock),
    )
}

#[cfg(test)]
#[path = "inventory_tests.rs"]
mod inventory_tests;
