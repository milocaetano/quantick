//! This build's identity: the one place the crate version and the stamped
//! commit are turned into data. `quantick_control_host::system` shapes and
//! docks the scope; `env!` must expand here.

use quantick_control_host::system::{BuildIdentity, BuiltBy};

/// This build, read at compile time.
pub(crate) const BUILD: BuildIdentity = BuildIdentity {
    application_version: env!("CARGO_PKG_VERSION"),
    git_commit: crate::launch::GIT_COMMIT,
};

/// The marker the system scope reads [`BUILD`] through.
pub(crate) struct ThisBuild;

impl BuiltBy for ThisBuild {
    const BUILD: BuildIdentity = BUILD;
}
