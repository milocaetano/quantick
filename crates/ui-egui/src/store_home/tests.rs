use super::*;

/// Under test every cockpit row resolves where its deleted shim's scratch
/// answer was: the store's own file in this thread's test home, the
/// workspaces beside the layouts, and the paper sidecar in a fresh file of
/// its own. A row that drifts would open the app on someone else's cockpit.
#[test]
fn every_cockpit_row_keeps_its_shim_scratch_path() {
    use quantick_stores::{appearance, layouts, workspaces};
    let test_path = |file| quantick_stores::home::test_path(file, crate::scratch::thread_dir);
    for store in COCKPIT_STORES {
        let resolved = (store.path)(store.file);
        match store.key {
            "workspaces" => assert_eq!(
                resolved,
                workspaces::path_beside(&test_path(layouts::LAYOUTS_FILE)),
                "{}",
                store.key
            ),
            "paper_state" => {
                assert!(
                    resolved.starts_with(crate::scratch::thread_dir("paper-state")),
                    "{}",
                    store.key
                );
                assert_ne!(
                    resolved,
                    (store.path)(store.file),
                    "a fresh sidecar per call"
                );
            }
            "appearance" => assert_eq!(
                resolved,
                quantick_shell_runtime::operator_home::operator_paths()
                    .theme
                    .clone()
                    .map_or_else(|| test_path(appearance::THEME_FILE), PathBuf::from),
                "{}",
                store.key
            ),
            _ => assert_eq!(resolved, test_path(store.file), "{}", store.key),
        }
    }
}

/// The trading lock, its day file, the paper sidecar and the journal home
/// resolve exactly where they did before the paper home moved into
/// `quantick_shell_runtime`: a test build's lock files are fresh scratch files
/// of their own, the journal is this thread's `paper-home` folder, and the
/// shipped home is `<documents>/Quantick/<file>`. The scratch reaches the
/// runtime only because this crate injects it.
#[test]
fn the_trading_lock_day_state_and_journal_paths_did_not_move() {
    use quantick_paper::trading_lock::store::{DAY_FILE, RULES_FILE};
    use quantick_shell_runtime::paper_home::{JOURNAL_SCRATCH, shelf_dir};
    let state = path(quantick_paper::state::STATE_FILE);
    for file in [quantick_paper::state::STATE_FILE, RULES_FILE, DAY_FILE] {
        let resolved = path(file);
        assert!(
            resolved.starts_with(crate::scratch::thread_dir("paper-state")),
            "{file}: {}",
            resolved.display()
        );
        assert_eq!(
            quantick_stores::home::resolve_in(shelf_dir(), file),
            quantick_platform::folders::documents_dir().map_or_else(
                || PathBuf::from(file),
                |documents| documents.join("Quantick").join(file)
            ),
            "{file}"
        );
    }
    let (journal, consolidated) = journal_home(None, None, &state);
    assert_eq!(journal, crate::scratch::thread_dir(JOURNAL_SCRATCH));
    assert_eq!(JOURNAL_SCRATCH, "paper-home");
    assert!(consolidated.is_none());
}
