use super::*;

/// A home path that does not exist yet: several of these tests assert on
/// what happens when the folder is missing, so it must not be created.
/// It sits inside this thread's own directory, which is removed when the
/// thread ends whether or not anything ever wrote there.
fn scratch() -> PathBuf {
    use std::sync::atomic::{AtomicU64, Ordering};
    static NEXT: AtomicU64 = AtomicU64::new(0);
    crate::scratch::thread_dir("paper-home-test")
        .join(NEXT.fetch_add(1, Ordering::Relaxed).to_string())
}

fn write(path: &Path, text: &str) {
    std::fs::create_dir_all(path.parent().expect("test paths have parents")).unwrap();
    std::fs::write(path, text).unwrap();
}

/// A minimal valid quantick-trades file — the parse gate lets only
/// real history into the home, so fixtures must be real history.
fn history_text(symbol: &str) -> String {
    history::write_header(symbol, history::SessionSource::Live)
}

#[test]
fn the_documents_home_hangs_off_the_documents_folder() {
    assert_eq!(
        default_trades_dir(Some(PathBuf::from("/docs"))),
        Path::new("/docs").join("Quantick").join("paper-trades"),
    );
    assert_eq!(
        default_trades_dir(None),
        PathBuf::from("paper-trades"),
        "no documents folder keeps the legacy cwd-relative behaviour"
    );
}

#[test]
fn explicit_choices_outrank_the_documents_home() {
    let documents = Some(PathBuf::from("/docs"));
    assert_eq!(
        chosen(Some("cfg"), Some("picked"), documents.clone()),
        PathBuf::from("picked"),
        "the in-app pick wins over the config"
    );
    assert_eq!(
        chosen(Some("cfg"), None, documents.clone()),
        PathBuf::from("cfg"),
        "the config wins over the default"
    );
    assert_eq!(
        chosen(None, None, documents),
        Path::new("/docs").join("Quantick").join("paper-trades"),
    );
}

#[test]
fn consolidation_copies_the_symbol_layout_and_reruns_change_nothing() {
    let root = scratch();
    let source = root.join("source");
    let dest = root.join("dest");
    write(
        &source.join("BTCUSDT").join("s1.csv"),
        &history_text("BTCUSDT"),
    );
    write(&source.join("BTCUSDT").join("notes.txt"), "not history\n");

    let first = consolidate_into(&dest, std::slice::from_ref(&source));
    assert_eq!(first.copied, 1);
    assert_eq!(first.imported(), 1);
    assert_eq!(
        std::fs::read_to_string(dest.join("BTCUSDT").join("s1.csv")).unwrap(),
        history_text("BTCUSDT")
    );
    assert!(
        source.join("BTCUSDT").join("s1.csv").exists(),
        "the source keeps its file - consolidation copies"
    );
    assert!(
        !dest.join("BTCUSDT").join("notes.txt").exists(),
        "only history files travel"
    );

    let second = consolidate_into(&dest, &[source]);
    assert_eq!(second.identical, 1, "a re-run finds the copy and skips");
    assert_eq!(second.imported(), 0);
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn a_name_clash_with_different_content_keeps_both_and_stays_idempotent() {
    let root = scratch();
    let source = root.join("source");
    let dest = root.join("dest");
    let laptop = history_text("WINQ26");
    let resident = history_text("WINQ26F");
    write(&source.join("WINQ26").join("s1.csv"), &laptop);
    write(&dest.join("WINQ26").join("s1.csv"), &resident);

    let first = consolidate_into(&dest, std::slice::from_ref(&source));
    assert_eq!(first.renamed, 1, "different content under one name");
    assert_eq!(
        std::fs::read_to_string(dest.join("WINQ26").join("s1.imported-1.csv")).unwrap(),
        laptop
    );
    assert_eq!(
        std::fs::read_to_string(dest.join("WINQ26").join("s1.csv")).unwrap(),
        resident,
        "the resident file is never overwritten"
    );

    let second = consolidate_into(&dest, &[source]);
    assert_eq!(
        second.identical, 1,
        "the renamed copy satisfies the next run"
    );
    assert_eq!(second.renamed, 0);
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn loose_files_travel_by_their_header_or_stay_behind() {
    let root = scratch();
    let source = root.join("source");
    let dest = root.join("dest");
    write(
        &source.join("loose.csv"),
        &history::write_header("WDO$", history::SessionSource::Live),
    );
    write(&source.join("junk.csv"), "not a history file at all\n");

    let summary = consolidate_into(&dest, std::slice::from_ref(&source));
    assert_eq!(summary.copied, 1, "the header names the folder");
    assert!(dest.join("WDO$").join("loose.csv").exists());
    assert_eq!(summary.ignored, 1, "no symbol, no guess");
    assert!(
        source.join("junk.csv").exists() && !dest.join("junk.csv").exists(),
        "the unreadable file stays exactly where it was"
    );
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn foreign_csvs_inside_symbol_folders_stay_behind() {
    let root = scratch();
    let source = root.join("source");
    let dest = root.join("dest");
    write(
        &source.join("EXPORTS").join("prices.csv"),
        "date,open,close\n",
    );
    write(
        &source.join("EXPORTS").join("real.csv"),
        &history_text("EXPORTS"),
    );

    let summary = consolidate_into(&dest, std::slice::from_ref(&source));
    assert_eq!(summary.copied, 1, "only the real history travels");
    assert_eq!(
        summary.ignored, 1,
        "the foreign csv is reported, not planted"
    );
    assert!(dest.join("EXPORTS").join("real.csv").exists());
    assert!(
        !dest.join("EXPORTS").join("prices.csv").exists(),
        "a price export must not live in the journal"
    );
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn the_rescue_runs_once_and_then_the_pick_wins_again() {
    let root = scratch();
    let documents = root.join("docs");
    let picked = root.join("picked");
    let legacy = root.join("legacy-cwd");
    let state_path = root.join("paper-state.toml");
    write(
        &picked.join("BTCUSDT").join("s1.csv"),
        &history_text("BTCUSDT"),
    );
    crate::state::save(
        &state_path,
        &crate::state::PaperState {
            trades_dir: Some(picked.display().to_string()),
            ..Default::default()
        },
    );

    // First launch: the rescue copies the pick into the home, retires
    // the pick, and stamps the home.
    let (home, summary) = resolve_startup_home(
        None,
        Some(&picked.display().to_string()),
        &state_path,
        Some(documents.clone()),
        &legacy,
    );
    let dest = documents.join("Quantick").join("paper-trades");
    assert_eq!(home, dest);
    assert_eq!(summary.expect("first launch consolidates").copied, 1);
    assert!(dest.join(".consolidated").exists(), "the home is stamped");
    assert_eq!(
        crate::state::load(&state_path).trades_dir,
        None,
        "the migrated pick is retired"
    );

    // The user picks a folder again: from now on it must win every
    // launch — the rescue never re-runs against it.
    let repicked = root.join("repicked");
    std::fs::create_dir_all(&repicked).unwrap();
    let (home, summary) = resolve_startup_home(
        None,
        Some(&repicked.display().to_string()),
        &state_path,
        Some(documents.clone()),
        &legacy,
    );
    assert_eq!(home, repicked, "a post-rescue pick is a standing choice");
    assert!(summary.is_none(), "and nothing is consolidated behind it");
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn an_unreadable_or_failing_pass_keeps_the_pick_and_the_rescue_pending() {
    let root = scratch();
    let documents = root.join("docs");
    // The "picked folder" is a FILE: exists, cannot be listed.
    let picked = root.join("picked-but-broken");
    write(&picked, "not a directory");
    let legacy = root.join("legacy-cwd");
    let state_path = root.join("paper-state.toml");
    crate::state::save(
        &state_path,
        &crate::state::PaperState {
            trades_dir: Some(picked.display().to_string()),
            ..Default::default()
        },
    );

    let (home, summary) = resolve_startup_home(
        None,
        Some(&picked.display().to_string()),
        &state_path,
        Some(documents.clone()),
        &legacy,
    );
    let dest = documents.join("Quantick").join("paper-trades");
    assert_eq!(home, dest, "the run still gets a working home");
    assert_eq!(
        summary.expect("a pass ran").source_unreadable,
        1,
        "the unlistable source is counted, not ignored"
    );
    assert!(
        !dest.join(".consolidated").exists(),
        "an incomplete pass must not claim the rescue is done"
    );
    assert_eq!(
        crate::state::load(&state_path).trades_dir,
        Some(picked.display().to_string()),
        "and the pick pointing at the user's trades is kept"
    );
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn a_source_that_is_or_holds_the_home_is_left_alone() {
    let root = scratch();
    let dest = root.join("dest");
    write(&dest.join("BTCUSDT").join("s1.csv"), "resident\n");

    let itself = consolidate_into(&dest, std::slice::from_ref(&dest));
    assert_eq!(itself, ImportSummary::default(), "never import the home");

    // The home nested inside a source: the parent scan must not pull
    // the home's own files through the loose-file path.
    let parent = consolidate_into(&dest, std::slice::from_ref(&root));
    assert_eq!(
        parent,
        ImportSummary::default(),
        "a folder holding the home contributes nothing of the home"
    );
    let _ = std::fs::remove_dir_all(&root);
}
