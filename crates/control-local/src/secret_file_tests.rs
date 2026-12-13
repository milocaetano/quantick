use super::*;
use crate::scratch::ScratchDir;

#[test]
fn the_file_holds_the_contents_and_goes_with_its_owner() {
    let scratch = ScratchDir::new("secret-file");
    let directory = scratch.join("instances");
    let published = publish_secret_in(&directory, "mt5-exec-1", b"abc").expect("publish");
    let path = published.path().to_path_buf();
    assert_eq!(path.extension().unwrap(), SECRET_FILE_EXTENSION);
    assert_eq!(std::fs::read(&path).unwrap(), b"abc");
    verify_private_file(&path).expect("private");
    drop(published);
    assert!(!path.exists(), "removed with its owner");
}

#[cfg(unix)]
#[test]
fn the_file_is_readable_by_its_owner_alone() {
    use std::os::unix::fs::PermissionsExt as _;
    let scratch = ScratchDir::new("secret-mode");
    let directory = scratch.join("instances");
    let published = publish_secret_in(&directory, "mt5-exec-2", b"abc").expect("publish");
    let mode = std::fs::metadata(published.path())
        .unwrap()
        .permissions()
        .mode();
    assert_eq!(mode & 0o777, 0o600);
}

#[test]
fn a_leftover_file_is_replaced() {
    let scratch = ScratchDir::new("secret-leftover");
    let directory = scratch.join("instances");
    let first = publish_secret_in(&directory, "mt5-exec-3", b"old").expect("publish");
    let path = first.path().to_path_buf();
    let _ = std::mem::ManuallyDrop::new(first);
    let second = publish_secret_in(&directory, "mt5-exec-3", b"new").expect("republish");
    assert_eq!(second.path(), path);
    assert_eq!(std::fs::read(&path).unwrap(), b"new");
}

#[test]
fn a_stem_that_could_name_another_path_is_refused() {
    let scratch = ScratchDir::new("secret-stem");
    let directory = scratch.join("instances");
    for stem in ["", "../x", "a/b", "a.json", "a b"] {
        assert!(
            publish_secret_in(&directory, stem, b"x").is_err(),
            "{stem:?}"
        );
    }
}

#[test]
fn discovery_never_reads_a_secret_file() {
    let scratch = ScratchDir::new("secret-discovery");
    let directory = scratch.join("instances");
    let _published = publish_secret_in(&directory, "mt5-exec-4", b"x").expect("publish");
    let report = crate::discovery::discover_descriptors_in(&directory).expect("discover");
    assert!(report.candidates.is_empty());
    assert!(report.issues.is_empty(), "{:?}", report.issues);
}
