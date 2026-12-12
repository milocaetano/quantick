//! Where the cockpit's stores live: the store row a window registers, a
//! store's file inside a home, and the one-time copy of a launch directory's
//! files into the durable home. The window supplies the home, the launch
//! directory, its store table and the override question; nothing here reads
//! the environment or asks the platform for a folder.

use crate::StoreError;
use std::path::{Path, PathBuf};

/// One store that remembers part of the cockpit. The consolidation sweep and
/// the workspace bundle both read the window's list of these.
pub struct CockpitStore {
    /// The store's workspace bundle section and log label; stable across
    /// renames of the file.
    pub key: &'static str,
    /// The file's name, in the durable home and the legacy launch directory.
    pub file: &'static str,
    /// The window's one resolver, asked with `file`, for this run (a scratch
    /// file under test).
    pub path: fn(&str) -> PathBuf,
    /// Parse this store's file with its real type, so a bundle is checked
    /// whole before any of it is written.
    pub validate: fn(&str) -> Result<(), StoreError>,
    /// Whether this store travels in a workspace bundle (the paper sidecar,
    /// results and machine facts, does not).
    pub in_bundle: bool,
    /// Top-level keys describing this installation (recent files, bookmarks,
    /// replay folder): stripped on capture and preserved on apply.
    pub local_keys: &'static [&'static str],
}

impl quantick_workspace::bundle::BundleStore for CockpitStore {
    fn key(&self) -> &str {
        self.key
    }
    fn included(&self) -> bool {
        self.in_bundle
    }
    fn local_keys(&self) -> &[&str] {
        self.local_keys
    }
    fn validate_text(&self, text: &str) -> Result<(), quantick_workspace::bundle::SectionError> {
        (self.validate)(text)
            .map_err(|error| quantick_workspace::bundle::SectionError::Malformed(error.to_string()))
    }
}

/// Marks the home as consolidated; in the home itself so the rescue stays
/// one-time from every launch directory.
pub const CONSOLIDATED_MARKER: &str = ".cockpit-consolidated";

/// The window's `resolve` with its home injected.
pub fn resolve_in(home: Option<PathBuf>, file: &str) -> PathBuf {
    home.map_or_else(|| PathBuf::from(file), |home| home.join(file))
}

/// What one consolidation pass did. Copies only: the launch directory keeps
/// every file, so running the pass again is safe.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct RescueSummary {
    pub copied: usize,
    /// Files the home already had, left as they are.
    pub kept: usize,
    /// Copies that failed with an I/O error (logged, source left in place).
    pub failed: usize,
}

impl RescueSummary {
    /// Whether this pass may stamp the home as consolidated. Not when it
    /// copied nothing (the real cockpit may be in another launch directory)
    /// nor when a copy failed: the pass must run again.
    pub const fn rescued_something(&self) -> bool {
        self.copied > 0 && self.failed == 0
    }
}

/// The window's `consolidate_once` with its home, legacy directory and the
/// override question injected, testable without process-wide env vars.
pub fn rescue_into(
    home: &Path,
    legacy: &Path,
    stores: &[CockpitStore],
    overridden: &dyn Fn(&str) -> bool,
) -> Option<RescueSummary> {
    // Before the marker check: a deleted home must exist again for stores to save.
    if let Err(error) = std::fs::create_dir_all(home) {
        tracing::warn!(
            target: "quantick::app",
            schema_version = 1_u8,
            event_code = "COCKPIT_HOME_UNAVAILABLE",
            path = %home.display(),
            %error,
            action = "keeping_launch_directory",
            "could not create the cockpit home"
        );
        return None;
    }
    let marker = home.join(CONSOLIDATED_MARKER);
    if marker.exists() {
        return None;
    }
    let mut summary = RescueSummary::default();
    for store in stores {
        // An env-overridden store (QA, autostart) is never copied into the home.
        if overridden(store.file) {
            continue;
        }
        let source = legacy.join(store.file);
        let dest = home.join(store.file);
        if dest.exists() {
            // The home is the truth; a stale launch-directory copy never replaces it.
            summary.kept += 1;
            continue;
        }
        if !source.exists() {
            continue;
        }
        // Through the durable replace, never `fs::copy`: a copy torn by a crash
        // would sit in the home as "the truth" and the original would never
        // be brought over again.
        match std::fs::read(&source)
            .and_then(|bytes| quantick_workspace::durable_file::replace(&dest, bytes))
        {
            Ok(()) => {
                summary.copied += 1;
                tracing::info!(
                    target: "quantick::app",
                    schema_version = 1_u8,
                    event_code = "COCKPIT_RESCUED",
                    store = store.key,
                    from = %source.display(),
                    to = %dest.display(),
                    action = "copied_to_home",
                    "brought a cockpit store into the durable home"
                );
            }
            Err(error) => {
                summary.failed += 1;
                tracing::warn!(
                    target: "quantick::app",
                    schema_version = 1_u8,
                    event_code = "COCKPIT_RESCUE_FAILED",
                    store = store.key,
                    from = %source.display(),
                    %error,
                    action = "left_in_place",
                    "could not copy a cockpit store into the durable home"
                );
            }
        }
    }
    if summary.rescued_something() {
        write_marker(&marker);
    }
    Some(summary)
}

/// What the trader is told after a rescue (names the folder, says "copied"),
/// or `None` when nothing moved.
pub fn rescue_toast(summary: &RescueSummary, home: &Path) -> Option<String> {
    if summary.copied == 0 {
        return None;
    }
    Some(format!(
        "Your saved settings now live in {} — {} file(s) copied there, originals untouched",
        home.display(),
        summary.copied
    ))
}

/// Stamp the home as consolidated. A failed write re-runs the rescue next
/// launch, which is safe: it never copies over what the home has.
fn write_marker(marker: &Path) {
    if let Err(error) = std::fs::write(
        marker,
        "quantick wrote this after bringing the cockpit stores it found in a launch \
         directory into this folder; deleting it re-runs that one-time import.\n",
    ) {
        tracing::warn!(
            target: "quantick::app",
            schema_version = 1_u8,
            event_code = "COCKPIT_MARKER_FAILED",
            path = %marker.display(),
            %error,
            action = "rescue_reruns_next_launch",
            "could not stamp the cockpit home as consolidated"
        );
    }
}

#[cfg(any(test, feature = "test-support"))]
thread_local! {
    /// Which scratch home this thread's stores resolve to. See [`test_path`].
    static TEST_HOME_EPOCH: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

/// Give the app a test is about to build a scratch home of its own.
///
/// Called by the test harness's app constructor. Without it, two apps built
/// on one thread would share a cockpit and the second would open on the
/// first's arrangement — an order-dependent failure that passes in parallel
/// CI and appears the moment someone serializes the run to debug something
/// else.
#[cfg(any(test, feature = "test-support"))]
pub fn next_test_home() {
    TEST_HOME_EPOCH.with(|epoch| epoch.set(epoch.get() + 1));
}

/// A scratch home for stores built by a test, per thread and per epoch, in
/// the caller's own `thread_dir` (its `quantick_test_support::scratch!`), so
/// the path opens with the caller's package name.
///
/// Stable within a process and distinct per file, so a `default_path()` a
/// test calls twice answers twice the same — and no test can reach the real
/// documents folder.
#[cfg(any(test, feature = "test-support"))]
pub fn test_path(file: &str, thread_dir: fn(&str) -> PathBuf) -> PathBuf {
    // Two requirements pull against each other. A path resolved twice inside
    // one test must answer twice the same, or the bundle would write to a
    // different file than the app is reading. And two tests must never share
    // a cockpit, or one restores the other's — which the per-call counters
    // this replaced did give, and `--test-threads=1` would otherwise take
    // away, since libtest then runs every test on the same thread.
    //
    // So: stable per (run, thread, epoch), where the epoch is bumped by
    // `next_test_home` when a test builds an app.
    // `thread_dir` supplies the rest: a token no other run can reproduce, the
    // thread, creation, and removal when the test's thread ends. The epoch is
    // this module's own contribution to the label.
    let home = thread_dir(&format!(
        "home-{}",
        TEST_HOME_EPOCH.with(std::cell::Cell::get)
    ));
    home.join(file)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    fn scratch(name: &str) -> crate::scratch::ScratchDir {
        crate::scratch::ScratchDir::new(name)
    }

    fn no_path(_: &str) -> PathBuf {
        PathBuf::new()
    }

    fn any_text(_: &str) -> Result<(), StoreError> {
        Ok(())
    }

    /// Two stores with the window's own file names, so the mechanism is
    /// proven here and the window's table only has to be well formed.
    pub(crate) const STORES: &[CockpitStore] = &[
        CockpitStore {
            key: "ui_state",
            file: "ui-state.toml",
            path: no_path,
            validate: any_text,
            in_bundle: true,
            local_keys: &[],
        },
        CockpitStore {
            key: "chart_layers",
            file: "chart-layers.toml",
            path: no_path,
            validate: any_text,
            in_bundle: true,
            local_keys: &[],
        },
    ];

    /// The whole point of the module: the answer does not depend on where the
    /// app was launched from.
    #[test]
    fn a_store_resolves_into_the_home_not_the_launch_directory() {
        let home = scratch("resolve");
        assert_eq!(
            resolve_in(Some(home.path().to_path_buf()), "ui-state.toml"),
            home.join("ui-state.toml")
        );
    }

    /// Honest, rather than inventing a folder the user cannot find.
    #[test]
    fn without_a_documents_folder_the_old_relative_name_stands() {
        assert_eq!(
            resolve_in(None, "ui-state.toml"),
            PathBuf::from("ui-state.toml")
        );
    }

    /// Nothing is overridden — the plain case for every rescue test below.
    fn nothing_overridden(_env: &str) -> bool {
        false
    }

    #[test]
    fn the_rescue_copies_the_launch_directory_into_an_empty_home() {
        let home = scratch("rescue-home");
        let legacy = scratch("rescue-legacy");
        std::fs::write(legacy.join("ui-state.toml"), "version = 1\ntabs = []\n").unwrap();
        std::fs::write(legacy.join("chart-layers.toml"), "version = 1\n").unwrap();
        let summary =
            rescue_into(&home, &legacy, STORES, &nothing_overridden).expect("the rescue runs");
        assert_eq!(summary.copied, 2, "both stores reach the home");
        assert_eq!(summary.failed, 0);
        assert!(home.join("ui-state.toml").exists());
        assert!(
            legacy.join("ui-state.toml").exists(),
            "a rescue copies and never moves"
        );
    }

    /// The one-time-ness lives in the home, so it holds from every launch
    /// directory rather than from the one that happened to run first.
    #[test]
    fn the_rescue_runs_once_however_the_app_is_launched() {
        let home = scratch("rescue-once-home");
        let legacy = scratch("rescue-once-legacy");
        std::fs::write(legacy.join("ui-state.toml"), "version = 1\ntabs = []\n").unwrap();
        assert!(
            rescue_into(&home, &legacy, STORES, &nothing_overridden).is_some(),
            "the first pass runs"
        );
        assert!(
            rescue_into(
                &home,
                Path::new("some/other/checkout"),
                STORES,
                &nothing_overridden
            )
            .is_none(),
            "a second launch from anywhere else finds the marker"
        );
    }

    /// The failure that would make this module worse than the bug it fixes.
    ///
    /// A trader whose cockpit lives in one checkout opens the app once from
    /// somewhere else — a desktop shortcut, another worktree. That pass finds
    /// nothing. If it stamped the home anyway, the rescue would be over
    /// before it ever saw the folder that mattered, and the arrangement would
    /// be lost for good.
    #[test]
    fn a_pass_that_found_nothing_does_not_end_the_rescue() {
        let home = scratch("rescue-empty-home");
        let empty = scratch("rescue-empty-launch");
        let real = scratch("rescue-real-cockpit");
        std::fs::write(real.join("ui-state.toml"), "version = 1\ntabs = []\n").unwrap();

        let first = rescue_into(&home, &empty, STORES, &nothing_overridden).expect("the pass runs");
        assert_eq!(first.copied, 0, "that folder held no cockpit");
        assert!(
            !home.join(CONSOLIDATED_MARKER).exists(),
            "and an empty pass must not declare the rescue done"
        );

        let second =
            rescue_into(&home, &real, STORES, &nothing_overridden).expect("the next launch tries");
        assert_eq!(second.copied, 1, "the real cockpit is still rescued");
        assert!(
            home.join(CONSOLIDATED_MARKER).exists(),
            "and now the rescue is over"
        );
    }

    /// A failed copy must not end the rescue either.
    #[test]
    fn a_pass_that_failed_does_not_end_the_rescue() {
        let home = scratch("rescue-failed-home");
        let legacy = scratch("rescue-failed-legacy");
        std::fs::write(legacy.join("ui-state.toml"), "version = 1\ntabs = []\n").unwrap();
        // A directory where the copy expects to write a file: the rename
        // fails, which is the shape of any I/O refusal here.
        std::fs::create_dir_all(home.join("ui-state.toml")).unwrap();
        let summary =
            rescue_into(&home, &legacy, STORES, &nothing_overridden).expect("the pass runs");
        assert_eq!(summary.copied, 0);
        assert!(
            !home.join(CONSOLIDATED_MARKER).exists(),
            "a pass that could not finish runs again next launch"
        );
    }

    /// After the first rescue the home is the truth. A cockpit left in an old
    /// checkout must not be able to reach back and overwrite it.
    #[test]
    fn a_home_that_already_has_the_store_is_never_overwritten() {
        let home = scratch("rescue-keep-home");
        let legacy = scratch("rescue-keep-legacy");
        std::fs::write(
            home.join("ui-state.toml"),
            "version = 1\n# the home's own\n",
        )
        .unwrap();
        std::fs::write(
            legacy.join("ui-state.toml"),
            "version = 1\n# the stale one\n",
        )
        .unwrap();
        let summary =
            rescue_into(&home, &legacy, STORES, &nothing_overridden).expect("the rescue runs");
        assert_eq!(summary.kept, 1);
        assert_eq!(summary.copied, 0);
        assert!(
            std::fs::read_to_string(home.join("ui-state.toml"))
                .unwrap()
                .contains("the home's own"),
            "the home keeps its answer"
        );
    }

    /// Running the pass again after a partial failure has to be safe, which
    /// is exactly what copy-never-move plus never-overwrite buys.
    #[test]
    fn a_second_pass_after_a_cleared_marker_changes_nothing() {
        let home = scratch("rescue-idempotent-home");
        let legacy = scratch("rescue-idempotent-legacy");
        std::fs::write(legacy.join("ui-state.toml"), "version = 1\ntabs = []\n").unwrap();
        let first = rescue_into(&home, &legacy, STORES, &nothing_overridden).expect("first");
        std::fs::remove_file(home.join(CONSOLIDATED_MARKER)).unwrap();
        let second = rescue_into(&home, &legacy, STORES, &nothing_overridden).expect("second");
        assert_eq!(first.copied, 1);
        assert_eq!(second.copied, 0, "nothing is copied twice");
        assert_eq!(second.kept, 1);
    }

    /// A scratch file belonging to a QA run is not this installation's
    /// cockpit and must not be copied into the trader's home.
    #[test]
    fn a_store_under_an_environment_override_is_left_out_of_the_rescue() {
        let home = scratch("rescue-env-home");
        let legacy = scratch("rescue-env-legacy");
        std::fs::write(legacy.join("ui-state.toml"), "version = 1\ntabs = []\n").unwrap();
        let summary = rescue_into(&home, &legacy, STORES, &|file| file == "ui-state.toml")
            .expect("the rescue runs");
        assert_eq!(summary.copied, 0, "the overridden store is skipped");
        assert!(!home.join("ui-state.toml").exists());
    }
}
