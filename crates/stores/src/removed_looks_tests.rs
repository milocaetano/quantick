//! The one copy of a file from before the first save over it, when two
//! programs make it at the same time.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
use super::*;

mod scratch {
    quantick_test_support::scratch!();
}

const ORIGINAL: &str = "active = 'dense tape'";
/// What another program's save leaves: nothing removed, or a removed look it
/// kept in the file.
const SAVED_OVER: [&str; 2] = [
    "active = 'mini index regions'",
    "active = 'dense tape' # saved",
];

fn holds(text: &str) -> bool {
    text.contains("dense tape")
}

/// Another program made the copy after this one looked for it, and has already
/// saved over the original: its good copy stays.
#[test]
fn a_copy_made_meanwhile_is_never_replaced_by_the_save() {
    for saved in SAVED_OVER {
        let dir = scratch::ScratchDir::new("copy-race");
        let path = dir.path().join("bubbles.toml");
        let copy = backup_path(&path);
        std::fs::write(&path, ORIGINAL).unwrap();
        copy_aside(&path, &copy, holds).unwrap();
        std::fs::write(&path, saved).unwrap();
        copy_aside(&path, &copy, holds).unwrap();
        assert_eq!(std::fs::read_to_string(&copy).unwrap(), ORIGINAL, "{saved}");
    }
}

/// Many programs at once, each saving over the original as soon as its copy is
/// made: whoever wins, the copy is the original, whole.
#[test]
fn programs_starting_together_keep_the_original() {
    let dir = scratch::ScratchDir::new("copies-at-once");
    let path = dir.path().join("bubbles.toml");
    std::fs::write(&path, ORIGINAL).unwrap();
    let start = std::sync::Barrier::new(8);
    let made = std::thread::scope(|scope| {
        let program = || {
            start.wait();
            let made = back_up(&path, holds).is_ok();
            // One whose copy failed leaves the file alone, and tries again later.
            made && crate::atomic_write::atomic_write(&path, SAVED_OVER[1]).is_ok()
        };
        let programs: Vec<_> = (0..8).map(|_| scope.spawn(program)).collect();
        let ended = programs.into_iter().map(|program| program.join().unwrap());
        ended.filter(|&made| made).count()
    });
    assert!(made > 0, "one of them saves");
    let copy = std::fs::read_to_string(backup_path(&path)).unwrap();
    assert_eq!(copy, ORIGINAL);
}
