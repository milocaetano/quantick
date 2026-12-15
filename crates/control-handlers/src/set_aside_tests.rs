//! The read answers the stores' records in path order with the fields each
//! kind carries; what became of a file is `quantick_stores`' own test.

use quantick_control_host::actions::ActionRegistry;
use serde_json::{Value, json};

use super::*;
use crate::test_support::{FakeAccess, FakeWindow};

fn files_under(dir: &std::path::Path) -> Vec<Value> {
    let mut registry = ActionRegistry::<(), FakeAccess>::new();
    register(&mut registry).unwrap();
    let call = registry
        .lookup(SET_ASIDE_FILES_CAPABILITY_ID, 1)
        .expect(SET_ASIDE_FILES_CAPABILITY_ID);
    let answer = (call.handler)(
        &mut (),
        &mut FakeAccess::with_budget(0),
        &FakeWindow::trader(),
        &json!({}),
    )
    .unwrap();
    let dir = dir.to_string_lossy().into_owned();
    answer["files"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|file| file["path"].as_str().unwrap().starts_with(&dir))
        .cloned()
        .collect()
}

#[test]
fn the_read_lists_a_newer_and_a_corrupt_file_in_path_order_and_nothing_else_when_clean() {
    let scratch = crate::scratch::ScratchDir::new("set-aside-read");
    let dir = scratch.path();
    assert_eq!(files_under(dir), Vec::<Value>::new(), "nothing set aside");

    let parse = |text: &str| {
        toml::from_str::<toml::Table>(text)
            .map(|_| ())
            .map_err(|error| versioned_store::Unusable::Unreadable(error.to_string()))
    };
    let (newer, broken) = (dir.join("a.toml"), dir.join("b.toml"));
    std::fs::write(&newer, "version = 9\n").unwrap();
    std::fs::write(&broken, "not [valid").unwrap();
    let newer_parse = |_: &str| Err::<(), _>(versioned_store::Unusable::Newer(9));
    let _ = versioned_store::open(&newer, "Test store", newer_parse);
    let _ = versioned_store::open(&broken, "Test store", parse);

    let files = files_under(dir);
    assert_eq!(files.len(), 2, "{files:?}");
    assert_eq!(files[0]["path"], newer.to_string_lossy().as_ref());
    assert_eq!(files[0]["kind"], "newer_kept");
    assert_eq!(files[0]["version"], 9);
    assert!(files[0].get("renamed_to").is_none());
    assert_eq!(files[1]["kind"], "set_aside");
    assert_eq!(
        files[1]["renamed_to"],
        dir.join("b.toml.unreadable-1").to_string_lossy().as_ref()
    );
    assert!(files[1].get("version").is_none());
    let notices = versioned_store::notices();
    assert!(
        files
            .iter()
            .all(|file| notices.iter().any(|(_, text)| file["notice"] == *text)),
        "the toast's own text"
    );
}
