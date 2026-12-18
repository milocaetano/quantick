//! The control plane's registries over the running application.

#[cfg(test)]
use crate::app::ControlWindow;

/// The projection registry over the running application: the generic
/// registry with the window's port as its host, which every family docks
/// into.
#[cfg(test)]
pub(crate) type ProjectionRegistry =
    quantick_control_host::projection::ProjectionRegistry<ControlWindow>;

/// The window's lens: the scene, feed and pointer reads and this build, each
/// implemented beside the projection it serves.
pub(crate) struct Lens;
