//! The operator's folders for this run: the per-run overrides the launch
//! root read from the environment, installed once for every store to ask.

use std::ffi::OsString;
use std::sync::OnceLock;

use quantick_stores::launch_env::{LaunchEnv, OperatorPaths};

static OPERATOR_PATHS: OnceLock<OperatorPaths> = OnceLock::new();

/// Hand the stores their folders. Called once by `main`, before any store is
/// read; a second call is ignored.
pub fn install(paths: OperatorPaths) {
    let _ = OPERATOR_PATHS.set(paths);
}

/// [`install`] for the composition root: the launch document's paths, plus
/// the one folder the system states rather than a quantick variable, the sync
/// client's own root, read through `lookup`.
pub fn install_at_launch(launch: &LaunchEnv, lookup: fn(&'static str) -> Option<OsString>) {
    install(OperatorPaths {
        synced_root: lookup(quantick_replay::home::SYNCED_ROOT_ENV),
        ..launch.paths.clone()
    });
}

/// The operator's folders for this run. Nothing installed — every test —
/// means no override, so a test never reads the trader's own environment.
#[must_use]
pub fn operator_paths() -> &'static OperatorPaths {
    OPERATOR_PATHS.get_or_init(OperatorPaths::default)
}
