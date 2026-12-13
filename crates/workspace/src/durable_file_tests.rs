use super::*;
use crate::scratch::ScratchDir;
use crate::write_refusal::{WritesRefused, refuse_writes_on_this_thread};

#[test]
fn a_write_replaces_the_file_and_leaves_no_temp() {
    let dir = ScratchDir::new("durable-file-ok");
    let path = dir.join("store.toml");
    std::fs::write(&path, "old").unwrap();
    replace(&path, "new").expect("written");
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "new");
    assert!(!temp_sibling(&path).exists());
}

/// The rename fails because the destination is a folder: the bytes reached
/// the temp sibling, which must not outlive the failure.
#[test]
fn a_failed_rename_removes_the_temp() {
    let dir = ScratchDir::new("durable-file-rename");
    let path = dir.join("store.toml");
    std::fs::create_dir_all(path.join("occupied")).unwrap();
    assert!(replace(&path, "new").is_err());
    assert!(
        path.join("occupied").is_dir(),
        "the destination is untouched"
    );
    assert!(!temp_sibling(&path).exists());
}

/// The temp write fails: the trader's file keeps its old text.
#[test]
fn a_failed_write_leaves_the_original_whole() {
    let dir = ScratchDir::new("durable-file-blocked");
    let path = dir.join("store.toml");
    std::fs::write(&path, "old").unwrap();
    std::fs::create_dir_all(temp_sibling(&path)).unwrap();
    assert!(replace(&path, "new").is_err());
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "old");
}

#[test]
fn a_session_that_writes_no_store_writes_nothing() {
    let dir = ScratchDir::new("durable-file-refused");
    let path = dir.join("store.toml");
    refuse_writes_on_this_thread(Some(WritesRefused {
        hooks: vec!["QUANTICK_UI_STATE".to_owned()],
    }));
    let refused = replace(&path, "new");
    refuse_writes_on_this_thread(None);
    assert!(refused.is_err());
    assert!(!path.exists() && !temp_sibling(&path).exists());
}
