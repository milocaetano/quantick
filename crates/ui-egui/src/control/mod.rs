//! On-demand semantic observation of the running application.
//!
//! This module is the UI-hosted implementation of the transport-neutral
//! contracts in `quantick-control`. Semantic projection stays on a bounded
//! application-thread port; authentication, framing, and socket I/O stay in
//! the local gateway workers.

mod addressed_pane;
mod annotate;
pub(crate) mod chart;
mod drawing_magnet;
mod feed;
mod gateway;
mod health;
mod interaction;
pub(crate) mod inventory;
pub(crate) mod layout;
mod pane_bubbles;
mod ports;
mod tab_scopes;
pub(crate) use interaction::drawing_band_name;
#[cfg(test)]
pub(crate) use interaction::flow_cell_snapshot;
mod registry;
pub(crate) mod retry_matrix;
mod scene;
mod system;
mod types;
mod workspace;

pub(crate) use drawing_magnet::{flip_rail_magnet, journal_own_magnet_flip};
#[cfg(test)]
pub(crate) use quantick_control::annotation::{
    FIB_PROJECTION_CAPABILITY_ID, FIB_RETRACEMENT_CAPABILITY_ID, PARALLEL_CHANNEL_CAPABILITY_ID,
    PROFILE_CAPABILITY_ID, RECTANGLE_CAPABILITY_ID, TREND_LINE_CAPABILITY_ID,
};
#[cfg(test)]
pub(crate) use quantick_control_host::authority::SNAPSHOT_CAPABILITY_ID;
pub(crate) use quantick_control_wire::indicator_guide::INDICATOR_GUIDE_CAPABILITY_ID;
#[cfg(test)]
pub(crate) use scene::scene_snapshot;

pub(crate) use gateway::{
    AccessPanel, ControlAccess, MARK_SHORTCUT, harvest_screenshot, request_capture,
};
#[cfg(test)]
pub(crate) use gateway::{assert_native_panel_widgets, deliver_screenshot, repaint};

#[cfg(test)]
use quantick_control_host::projection::ProjectionRegistryError;
#[cfg(test)]
use registry::ProjectionRegistry;

/// Run the registered action `id` on `window`, as the gateway does once a
/// call is admitted.
#[cfg(test)]
pub(crate) fn invoke_action(
    window: &mut crate::app::ControlWindow,
    access: &mut ControlAccess,
    actor: &quantick_control::envelope::ActorContext,
    id: &str,
    input: serde_json::Value,
) -> Result<serde_json::Value, quantick_control::error::ControlError> {
    let actions = quantick_control_handlers::standard::standard_actions(false)
        .expect("built-in action registry must be valid");
    let action = actions
        .lookup(id, quantick_control_host::authority::CAPABILITY_VERSION)
        .expect("the action is registered");
    (action.handler)(window, access, actor, &input)
}

/// Every registered action as its id and version.
#[cfg(test)]
pub(crate) fn registered_action_versions() -> Vec<(String, u32)> {
    quantick_control_handlers::standard::standard_actions::<crate::app::ControlWindow, ControlAccess>(false)
        .expect("built-in action registry must be valid")
        .descriptors()
        .map(|descriptor| (descriptor.id.as_str().to_owned(), descriptor.version))
        .collect()
}

/// The control plane for a launch, or none when a built-in registry is
/// invalid: the app then runs without it, and the log says why.
pub(crate) fn launch_access(available: bool) -> Option<ControlAccess> {
    standard_access(available)
        .map_err(|error| {
            tracing::error!(target: "quantick::app", schema_version = 1_u8, event_code = "CONTROL_PLANE_UNAVAILABLE", %error, action = "run_without_control_plane", "a built-in control registry is invalid");
        })
        .ok()
}

/// The control plane over this window's registries; an error means a
/// built-in registry is invalid.
pub(crate) fn standard_access(
    available: bool,
) -> Result<ControlAccess, Box<dyn std::error::Error>> {
    ControlAccess::standard::<registry::Lens>(available, system::BUILD)
}

/// The control plane a test drives, without the strategy provider.
#[cfg(test)]
pub(crate) fn new_access() -> ControlAccess {
    standard_access(false).expect("built-in control registries are valid")
}

/// The standard snapshot modules over this window, read through its lens and
/// stamped by the process clock.
#[cfg(test)]
pub(crate) fn standard_registry() -> Result<ProjectionRegistry, ProjectionRegistryError> {
    quantick_control_handlers::standard::standard_projections::<_, registry::Lens>(
        std::sync::Arc::new(quantick_shell_runtime::control_hosting::SystemClock),
    )
}
