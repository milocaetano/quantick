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
    let summary = rescue_into(&home, &legacy, STORES, &nothing_overridden).expect("the pass runs");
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
