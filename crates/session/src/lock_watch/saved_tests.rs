use std::path::PathBuf;
use std::time::Instant;

use quantick_indicators::InputValue;
use quantick_stores::watched_locks::FILE;

use super::*;
use crate::lock_watch::tests::{Engine, REFUSES};
use crate::scratch::ScratchDir;

fn open(path: &Path) -> WatchedLocks {
    let mut locks = WatchedLocks::new(LockWatch::new(Engine::new(), Instant::now));
    locks.open(path);
    locks
}

fn file(label: &str) -> (ScratchDir, PathBuf) {
    let dir = ScratchDir::new(label);
    let path = dir.join(FILE);
    (dir, path)
}

/// Each watched lock's name, text and inputs.
fn list(locks: &WatchedLocks) -> Vec<(String, String, Vec<InputValue>)> {
    (locks.watch.locks().iter())
        .map(|lock| {
            (
                lock.script.clone(),
                lock.source.to_string(),
                lock.inputs.clone(),
            )
        })
        .collect()
}

#[test]
fn a_restart_watches_the_same_texts_with_the_same_inputs() {
    let (_dir, path) = file("watched-restart");
    let mut locks = open(&path);
    let edited = format!("{REFUSES} // edited");
    locks.watch("a.js", REFUSES).expect("a lock");
    locks.watch("b.js", REFUSES).expect("a lock");
    locks
        .set_inputs("a.js", vec![InputValue::Int(7)])
        .expect("watched");
    locks.watch("b.js", &edited).expect("the newer text");
    let expected = [
        (
            "a.js".to_owned(),
            REFUSES.to_owned(),
            vec![InputValue::Int(7)],
        ),
        ("b.js".to_owned(), edited, vec![InputValue::Int(3)]),
    ];
    assert_eq!(list(&locks), expected);
    assert_eq!(list(&open(&path)), expected);

    assert!(locks.stop("a.js").expect("saves"));
    assert!(!locks.stop("a.js").expect("nothing to do"));
    assert_eq!(list(&open(&path)), expected[1..]);
}

#[test]
fn a_kept_lock_that_no_longer_loads_stays_and_says_so() {
    let (_dir, path) = file("watched-broken");
    let lock = |script: &str, source: &str| SavedLock {
        script: script.to_owned(),
        source: source.to_owned(),
        inputs: Vec::new(),
    };
    let (kept, _) = WatchedLocksFile::open(&path);
    kept.save(&[lock("old.js", "nothing of the kind"), lock("a.js", REFUSES)])
        .expect("saves");
    let mut locks = open(&path);
    let broken = |locks: &WatchedLocks| -> Vec<String> {
        locks
            .broken()
            .map(|(lock, _)| lock.script.clone())
            .collect()
    };
    assert_eq!(broken(&locks), ["old.js"]);
    assert_eq!(list(&locks).len(), 1, "the other one is watched");
    let refused = locks.set_inputs("old.js", Vec::new()).map(|_| ());
    assert!(matches!(refused, Err(WatchRefusal::NotWatched(_))));
    locks.watch("b.js", REFUSES).expect("a lock");
    assert_eq!(broken(&open(&path)), ["old.js"], "no change drops it");

    locks.watch("old.js", REFUSES).expect("a lock now");
    assert!(broken(&locks).is_empty() && list(&locks).len() == 3);
}

#[test]
fn a_change_that_cannot_be_saved_changes_nothing() {
    let mut nowhere = WatchedLocks::new(LockWatch::new(Engine::new(), Instant::now));
    assert!(matches!(
        nowhere.watch("a.js", REFUSES),
        Err(WatchRefusal::NoFile)
    ));
    assert!(!nowhere.watch.watching());

    let (dir, path) = file("watched-unsaved");
    let mut locks = open(&path);
    for at in 0..MAX_WATCHED {
        locks.watch(&format!("{at}.js"), REFUSES).expect("a lock");
    }
    let many = locks.watch("more.js", REFUSES).map(|_| ());
    assert!(matches!(many, Err(WatchRefusal::TooMany)));
    locks.watch("0.js", REFUSES).expect("no more than before");

    // Nothing can be written once a folder stands where the file goes.
    std::fs::remove_file(&path).expect("removes");
    std::fs::create_dir(dir.join(FILE)).expect("a folder");
    let before = list(&locks);
    assert!(locks.stop("0.js").is_err());
    assert!(locks.set_inputs("0.js", vec![InputValue::Int(9)]).is_err());
    assert!(locks.watch("0.js", &format!("{REFUSES} 2")).is_err());
    assert_eq!(list(&locks), before);
}
