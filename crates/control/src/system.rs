//! Build identity vocabulary: the crate version and stamped commit that an
//! application hands into the control plane's system scope.

/// What only the application's build knows about itself.
#[derive(Clone, Copy, Debug)]
pub struct BuildIdentity {
    /// The application crate's version, `env!("CARGO_PKG_VERSION")` there.
    pub application_version: &'static str,
    /// The commit the build environment stamped, if it stamped one.
    pub git_commit: Option<&'static str>,
}

/// The build a system scope reports: a marker the application implements,
/// so the scope needs nothing of the host it is docked on.
pub trait BuiltBy {
    /// The build, read where `env!` expands: the application crate.
    const BUILD: BuildIdentity;
}
