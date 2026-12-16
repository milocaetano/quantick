use super::*;

/// The shelf every trader path hangs off — the journal, the cockpit stores,
/// the trading lock, its day file and the paper sidecar — is
/// `<documents>/Quantick`, exactly where it was before this module moved
/// out of the window crate. A drift here would open the app on an empty
/// lock and journal.
#[test]
fn the_shelf_is_the_documents_quantick_folder() {
    let documents = PathBuf::from("documents");
    assert_eq!(
        shelf_in(Some(documents.clone())),
        Some(documents.join("Quantick"))
    );
    assert_eq!(shelf_in(None), None);
    assert_eq!(shelf_dir(), shelf_in(documents_dir()));
}

fn scratch(name: &str) -> PathBuf {
    PathBuf::from("injected-scratch").join(name)
}

/// The caller's scratch wins over everything, and is asked for the journal
/// by the name it always was: a test journal never reaches a real folder,
/// and nothing is consolidated into it.
#[test]
fn an_injected_scratch_is_the_journal_home() {
    let (home, summary) = startup_home(
        Some("configured"),
        Some("stored"),
        Path::new("paper-state.toml"),
        Some(scratch),
        Some(OsStr::new("per-run")),
    );
    assert_eq!(home, PathBuf::from("injected-scratch").join("paper-home"));
    assert!(summary.is_none());
}

/// Without a scratch, the per-run folder wins over a configured or stored
/// pick and consolidates nothing.
#[test]
fn the_per_run_folder_outranks_every_pick() {
    let (home, summary) = startup_home(
        Some("configured"),
        Some("stored"),
        Path::new("paper-state.toml"),
        None,
        Some(OsStr::new("per-run")),
    );
    assert_eq!(home, PathBuf::from("per-run"));
    assert!(summary.is_none());
}
