//! The operator's folders for this run: the per-run overrides the launch
//! root read from the environment, installed once for every store to ask.

use std::sync::OnceLock;

use quantick_stores::launch_env::OperatorPaths;

static OPERATOR_PATHS: OnceLock<OperatorPaths> = OnceLock::new();

/// Hand the stores their folders. Called once by `main`, before any store is
/// read; a second call is ignored.
pub fn install(paths: OperatorPaths) {
    let _ = OPERATOR_PATHS.set(paths);
}

/// The operator's folders for this run. Nothing installed — every test —
/// means no override, so a test never reads the trader's own environment.
#[must_use]
pub fn operator_paths() -> &'static OperatorPaths {
    OPERATOR_PATHS.get_or_init(OperatorPaths::default)
}

#[cfg(test)]
#[path = "operator_home_tests.rs"]
mod operator_home_tests;
