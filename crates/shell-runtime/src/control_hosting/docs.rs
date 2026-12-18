//! Offline control-plane documentation dumps and test-only registry helpers.
//!
//! Contract: renders the capability inventory, retry matrix, and UI behaviour
//! matrix over any [`StandardHost`] and [`WindowLens`], and exposes test-only
//! direct action invocation and projection registry construction without
//! requiring callers to link `quantick-control-handlers`.
//! Owner: `quantick-shell-runtime`.

use std::sync::Arc;

use quantick_control::{envelope::ActorContext, error::ControlError, registry::RegistryError};
use quantick_control_handlers::{
    observer::ObserverContract,
    standard::{
        ContractError, StandardHost, WindowLens, capability_inventory_markdown as render_inventory,
        retry_matrix_markdown as render_retry_matrix, standard_actions,
        standard_contract as build_contract, standard_projections as build_projections,
    },
    ui_behaviour_matrix,
};
use quantick_control_host::{
    authority::CAPABILITY_VERSION,
    projection::{ProjectionRegistry, ProjectionRegistryError},
};

use super::{SystemClock, gateway::ControlAccess};

/// Render the UI behaviour matrix document.
#[must_use]
pub fn ui_behaviour_matrix_markdown() -> String {
    ui_behaviour_matrix::ui_behaviour_matrix_markdown()
}

/// Build the offline observer contract over `H` and `L`.
///
/// # Errors
/// Returns [`ContractError`] if a built-in registry is invalid.
pub fn standard_contract<H, L>() -> Result<ObserverContract<H, ControlAccess<H>>, ContractError>
where
    H: StandardHost + ?Sized + 'static,
    L: WindowLens<H> + 'static,
{
    build_contract::<H, ControlAccess<H>, L>(Arc::new(SystemClock))
}

/// Render the capability inventory document for `H` and `L`.
///
/// # Errors
/// Returns [`ContractError`] if a built-in registry is invalid.
pub fn capability_inventory_markdown<H, L>() -> Result<String, ContractError>
where
    H: StandardHost + ?Sized + 'static,
    L: WindowLens<H> + 'static,
{
    Ok(render_inventory(&standard_contract::<H, L>()?))
}

/// Render the retry matrix document for `H` and `L`.
///
/// # Errors
/// Returns [`ContractError`] if a built-in registry is invalid.
pub fn retry_matrix_markdown<H, L>() -> Result<String, ContractError>
where
    H: StandardHost + ?Sized + 'static,
    L: WindowLens<H> + 'static,
{
    render_retry_matrix(&standard_contract::<H, L>()?)
}

/// Whether a grant the gateway can hand out reaches `capability`.
#[must_use]
pub fn reachable_by_a_grant<H, L>(capability: &str) -> bool
where
    H: StandardHost + ?Sized + 'static,
    L: WindowLens<H> + 'static,
{
    let Ok(contract) = standard_contract::<H, L>() else {
        return false;
    };
    contract
        .registry()
        .capabilities()
        .find(|descriptor| descriptor.id.as_str() == capability)
        .and_then(|descriptor| {
            quantick_control_wire::retry_matrix::holder(contract.capabilities(), descriptor)
        })
        .is_some_and(|holder| holder.grantable)
}

/// Build the standard projection registry over `H` and `L` stamped by [`SystemClock`].
///
/// # Errors
/// Returns [`ProjectionRegistryError`] if a built-in projection fails to register.
pub fn standard_projections<H, L>() -> Result<ProjectionRegistry<H>, ProjectionRegistryError>
where
    H: StandardHost + ?Sized + 'static,
    L: WindowLens<H> + 'static,
{
    build_projections::<H, L>(Arc::new(SystemClock))
}

/// Run the registered action `id` on `window`, as the gateway does once admitted.
///
/// # Errors
/// Returns any refusal from the action handler or a missing registration.
pub fn invoke_action<H: StandardHost + ?Sized + 'static>(
    window: &mut H,
    access: &mut ControlAccess<H>,
    actor: &ActorContext,
    id: &str,
    input: serde_json::Value,
) -> Result<serde_json::Value, ControlError> {
    let actions = standard_actions::<H, ControlAccess<H>>(false)
        .map_err(|error| ControlError::invalid_request(error.to_string()))?;
    let action = actions
        .lookup(id, CAPABILITY_VERSION)
        .ok_or_else(|| ControlError::invalid_request(format!("unregistered action: {id}")))?;
    (action.handler)(window, access, actor, &input)
}

/// Every registered action as its `(id, version)` pair.
///
/// # Errors
/// Returns [`RegistryError`] if the built-in action registry is invalid.
pub fn registered_action_versions<H: StandardHost + ?Sized + 'static>()
-> Result<Vec<(String, u32)>, RegistryError> {
    let actions = standard_actions::<H, ControlAccess<H>>(false)?;
    Ok(actions
        .descriptors()
        .map(|descriptor| (descriptor.id.as_str().to_owned(), descriptor.version))
        .collect())
}

/// Every retry-matrix readback row joined across all registered families.
#[must_use]
pub fn retry_readbacks() -> &'static [quantick_control_wire::retry_matrix::Readback] {
    quantick_control_handlers::retry_matrix::READBACKS
}

/// Look up one retry-matrix readback row by capability id.
#[must_use]
pub fn retry_readback(
    capability: &str,
) -> Option<&'static quantick_control_wire::retry_matrix::Readback> {
    quantick_control_handlers::retry_matrix::readback(capability)
}
