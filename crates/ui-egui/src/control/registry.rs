//! The control plane's registries over the running application.
//!
//! The registries themselves — scope validation, revision tracking, the
//! capture budget, admission — are headless and live in
//! `quantick_control_host` and `quantick_control_handlers`, and what docks
//! into them is `quantick_control_handlers::standard`'s; the clock they are
//! stamped by is `quantick_shell_runtime::control_hosting`'s. What stays here
//! is what only the application can supply: the host state its projectors
//! read (the window's [`ControlWindow`] port) and the reads only the window
//! can make ([`Lens`]).

use crate::app::ControlWindow;

use super::gateway::ControlAccess;

/// The projection registry over the running application: the generic
/// registry with the window's port as its host, which every family docks
/// into.
pub(crate) type ProjectionRegistry =
    quantick_control_host::projection::ProjectionRegistry<ControlWindow>;

/// The action registry over this application, with the window as its host.
pub(crate) type ActionRegistry =
    quantick_control_host::actions::ActionRegistry<ControlWindow, ControlAccess>;

/// The observer contract the gateway serves over this window.
pub(crate) type ObserverContract =
    quantick_control_handlers::observer::ObserverContract<ControlWindow, ControlAccess>;

/// The window's lens: the scene, feed and pointer reads and this build, each
/// implemented beside the projection it serves.
pub(crate) struct Lens;
