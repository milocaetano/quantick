//! Build and runtime identity snapshot, and the system module that docks it.
//!
//! The build facts — the crate version and the commit the build environment
//! stamped — are the application's, so the application hands them in as a
//! [`BuildIdentity`] read at its own compile time ([`BuiltBy`]); the host
//! never claims its own version is the chart's.

use quantick_control::{
    handshake::CURRENT_PROTOCOL_VERSION,
    id::{ModuleId, SnapshotScopeId},
    limits::CONTROL_UI_BUDGET_US,
    registry::ModuleDescriptor,
    system::{BuildIdentity, BuiltBy},
    wire::WireU64,
};
use schemars::JsonSchema;

use crate::projection::{CaptureContext, ProjectionRegistry, ProjectionRegistryError};
use quantick_control::id::static_id;
use serde::{Deserialize, Serialize};

pub const SCOPE_ID: &str = "system.info";
pub const MODULE_ID: &str = "system";
pub const SCHEMA_VERSION: u32 = 1;

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct SystemSnapshot {
    pub application: String,
    pub application_version: String,
    pub control_protocol_version: u32,
    pub target_os: String,
    pub target_arch: String,
    pub target_family: String,
    pub build_profile: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub git_commit: Option<String>,
    pub git_commit_provenance: String,
    #[schemars(extend("x-unit" = "microseconds"))]
    pub ui_capture_budget_us: WireU64,
}

/// The snapshot for a build.
#[must_use]
pub fn snapshot(build: BuildIdentity) -> SystemSnapshot {
    let git_commit = build.git_commit.map(str::to_owned);
    SystemSnapshot {
        application: "quantick".to_owned(),
        application_version: build.application_version.to_owned(),
        control_protocol_version: CURRENT_PROTOCOL_VERSION,
        target_os: std::env::consts::OS.to_owned(),
        target_arch: std::env::consts::ARCH.to_owned(),
        target_family: std::env::consts::FAMILY.to_owned(),
        build_profile: if cfg!(debug_assertions) {
            "debug".to_owned()
        } else {
            "release".to_owned()
        },
        git_commit_provenance: if git_commit.is_some() {
            "build_environment".to_owned()
        } else {
            "unavailable_in_this_build".to_owned()
        },
        git_commit,
        ui_capture_budget_us: WireU64::new(CONTROL_UI_BUDGET_US),
    }
}

/// Dock the system module and its build-identity scope.
///
/// # Errors
/// A module or scope already docked.
pub fn register<H: ?Sized + 'static, B: BuiltBy + 'static>(
    registry: &mut ProjectionRegistry<H>,
) -> Result<(), ProjectionRegistryError> {
    let module_id = static_id(ModuleId::new(MODULE_ID));
    registry.register_module(
        ModuleDescriptor {
            id: module_id.clone(),
            title: "System".to_owned(),
            description: "Application build and runtime identity.".to_owned(),
        },
        revision::<H, B>,
    )?;
    registry.register_scope(
        static_id(SnapshotScopeId::new(SCOPE_ID)),
        module_id,
        SCHEMA_VERSION,
        "System information",
        "Reports the Quantick build, target, protocol, and capture budget.",
        &["observe", "observe.system"],
        project::<H, B>,
    )
}

fn revision<H: ?Sized, B: BuiltBy>(_host: &H) -> SystemSnapshot {
    snapshot(B::BUILD)
}

fn project<H: ?Sized, B: BuiltBy>(_host: &H, _context: CaptureContext) -> SystemSnapshot {
    snapshot(B::BUILD)
}

#[cfg(test)]
#[path = "system_tests.rs"]
mod tests;
