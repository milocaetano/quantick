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
                crate::launch::operator_paths()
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
