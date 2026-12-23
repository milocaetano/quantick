//! The one copy of a file from before the first save over it, when two
//! programs make it at the same time.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
use super::*;

mod scratch {
    quantick_test_support::scratch!();
}

/// Another program made the copy after this one looked for it, and has already
/// saved over the original: its good copy stays.
#[test]
fn a_copy_made_meanwhile_is_never_replaced() {
    let dir = scratch::ScratchDir::new("copy-race");
    let copy = dir.path().join("bubbles.toml.before-removed-looks");
    keep_copy(&copy, b"the original").unwrap();
    keep_copy(&copy, b"already saved over").unwrap();
    assert_eq!(std::fs::read(&copy).unwrap(), b"the original");
    let left: Vec<_> = std::fs::read_dir(dir.path()).unwrap().collect();
    assert_eq!(left.len(), 1, "no temporary file is left behind: {left:?}");
}

/// Many at once: whoever wins, every caller finds one whole copy, and it is
/// the one that stays.
#[test]
fn copies_made_at_once_leave_the_first_whole() {
    let dir = scratch::ScratchDir::new("copies-at-once");
    let copy = dir.path().join("bubbles.toml.before-removed-looks");
    let start = std::sync::Barrier::new(8);
    let seen: Vec<Vec<u8>> = std::thread::scope(|scope| {
        let runs: Vec<_> = (0..8_u8)
            .map(|n| {
                let (copy, start) = (&copy, &start);
                scope.spawn(move || {
                    start.wait();
                    keep_copy(copy, &vec![b'a' + n; 50_000]).unwrap();
                    std::fs::read(copy).unwrap()
                })
            })
            .collect();
        runs.into_iter().map(|run| run.join().unwrap()).collect()
    });
    let kept = std::fs::read(&copy).unwrap();
    assert_eq!(kept.len(), 50_000);
    assert!(seen.iter().all(|read| *read == kept));
}

/// Something that is not a file stands where the copy goes: an error, so the
/// caller leaves the original alone.
#[test]
fn a_folder_in_the_copys_place_is_an_error() {
    let dir = scratch::ScratchDir::new("copy-blocked");
    let copy = dir.path().join("taken");
    std::fs::create_dir(&copy).unwrap();
    assert!(keep_copy(&copy, b"the original").is_err());
}
