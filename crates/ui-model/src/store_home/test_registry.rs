//! The cockpit registry the bundle tests share: the window's stores, in its
//! order, over paths no test resolves.

use super::*;

/// Where a store of the test registry would live. Never resolved: every test
/// points `capture`/`apply` at a scratch folder of its own.
fn unresolved_path(_: &str) -> PathBuf {
    crate::scratch::thread_dir("cockpit-stores").join("unresolved-store.toml")
}

/// The cockpit registry the window assembles, over paths no test resolves.
pub(super) const COCKPIT_STORES: &[CockpitStore] = &cockpit_stores(unresolved_path);
