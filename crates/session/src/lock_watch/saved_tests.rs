use std::path::PathBuf;
use std::sync::atomic::Ordering;
use std::time::Instant;

use quantick_indicators::InputValue;
use quantick_stores::indicator_state::{SavedInput, SavedInputExt as _};
use quantick_stores::watched_locks::FILE;

use super::*;
use crate::lock_watch::tests::{Engine, NO_CORE, REFUSES, most};
use crate::scratch::ScratchDir;

fn open(path: &Path) -> WatchedLocks {
    let mut locks = WatchedLocks::new(LockWatch::new(Engine::new(), Instant::now), Engine::new());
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
                lock.inputs.values.clone(),
            )
        })
        .collect()
}

#[test]
fn a_restart_watches_the_same_texts_with_the_same_inputs() {
    let (_dir, path) = file("watched-restart");
    let mut locks = open(&path);
    let edited = format!("{REFUSES} // edited");
    locks
        .watch("a.js", REFUSES, None, None, false)
        .expect("a lock");
    locks
        .watch("b.js", REFUSES, None, None, false)
        .expect("a lock");
    locks.set_inputs("a.js", &most(7), false).expect("watched");
    locks
        .watch("a.js", REFUSES, None, None, false)
        .expect("the same text");
    locks
        .watch("b.js", &edited, None, None, false)
        .expect("the newer text");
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

    assert!(locks.stop("a.js", false).expect("saves"));
    assert!(!locks.stop("a.js", false).expect("nothing to do"));
    assert_eq!(list(&open(&path)), expected[1..]);
}

#[test]
fn a_kept_lock_that_no_longer_loads_stays_and_says_so() {
    let (_dir, path) = file("watched-broken");
    let lock = |script: &str, source: &str| SavedLock {
        id: script.to_owned(),
        script: script.to_owned(),
        source: source.to_owned(),
        names: Vec::new(),
        inputs: Vec::new(),
        unset: Vec::new(),
        counts: false,
        asset: None,
    };
    let (kept, _) = WatchedLocksFile::open(&path);
    kept.save(
        &[lock("old.js", "nothing of the kind"), lock("a.js", REFUSES)],
        None,
        Default::default(),
    )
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
    let refused = locks.set_inputs("old.js", &[], false).map(|_| ());
    assert!(matches!(refused, Err(WatchRefusal::NotWatched(_))));
    locks
        .watch("b.js", REFUSES, None, None, false)
        .expect("a lock");
    assert_eq!(broken(&open(&path)), ["old.js"], "no change drops it");

    locks
        .watch("old.js", REFUSES, None, None, false)
        .expect("a lock now");
    assert!(broken(&locks).is_empty() && list(&locks).len() == 3);
}

#[test]
fn an_engine_with_no_core_holds_the_launch_twice_and_loses_nothing() {
    let (_dir, path) = file("watched-no-core");
    let lock = |script: &str, source: &str| SavedLock {
        id: script.to_owned(),
        script: script.to_owned(),
        source: source.to_owned(),
        names: Vec::new(),
        inputs: vec![SavedInput::from_value(&InputValue::Int(7))],
        unset: Vec::new(),
        counts: false,
        asset: None,
    };
    let (kept, _) = WatchedLocksFile::open(&path);
    kept.save(
        &[NO_CORE, NO_CORE, REFUSES].map(|source| lock(source, source)),
        None,
        Default::default(),
    )
    .expect("saves");
    let engine = Engine::new();
    let mut locks = WatchedLocks::new(LockWatch::new(engine, Instant::now), engine);
    locks.open(&path);
    assert_eq!(engine.loads.load(Ordering::Relaxed), 2);
    assert!(locks.broken().all(|(_, fault)| fault.code == NOT_RUN));
    assert_eq!(locks.broken().count(), 3);

    let (again, dropped) = locks
        .watch(REFUSES, REFUSES, None, None, false)
        .expect("a lock");
    assert_eq!(again.inputs.values, [InputValue::Int(7)], "what it had");
    assert!(dropped.is_empty(), "{dropped:?}");
}

#[test]
fn a_change_that_cannot_be_saved_changes_nothing() {
    let mut nowhere = WatchedLocks::new(LockWatch::new(Engine::new(), Instant::now), Engine::new());
    assert!(matches!(
        nowhere.watch("a.js", REFUSES, None, None, false),
        Err(WatchRefusal::NoFile)
    ));
    assert!(!nowhere.watch.watching());

    let (dir, path) = file("watched-unsaved");
    let mut locks = open(&path);
    for at in 0..MAX_WATCHED {
        locks
            .watch(&format!("{at}.js"), REFUSES, None, None, false)
            .expect("a lock");
    }
    let many = locks
        .watch("more.js", REFUSES, None, None, false)
        .map(|_| ());
    assert!(matches!(many, Err(WatchRefusal::TooMany)));
    locks
        .watch("0.js", REFUSES, None, None, false)
        .expect("no more than before");

    // Nothing can be written once a folder stands where the file goes.
    std::fs::remove_file(&path).expect("removes");
    std::fs::create_dir(dir.join(FILE)).expect("a folder");
    let before = list(&locks);
    assert!(locks.stop("0.js", false).is_err());
    assert!(locks.set_inputs("0.js", &most(9), false).is_err());
    assert!(
        locks
            .watch("0.js", &format!("{REFUSES} 2"), None, None, false)
            .is_err()
    );
    assert_eq!(list(&locks), before);
}

#[test]
fn two_rows_of_one_script_are_two_rows() {
    let (_dir, path) = file("watched-rows");
    let mut locks = open(&path);
    locks.trades("WIN");
    let rows = |locks: &WatchedLocks| -> Vec<(String, Option<String>)> {
        let listed = locks.watch.locks().iter();
        listed
            .map(|lock| (lock.id.clone(), lock.asset.clone()))
            .collect()
    };
    let watch = |locks: &mut WatchedLocks, script: &str, row, asset| {
        let said = locks.watch(script, REFUSES, row, asset, false);
        said.map(|(lock, _)| lock.id.clone())
    };
    for _ in 0..2 {
        assert_eq!(
            watch(&mut locks, "a.js", None, None).expect("a row"),
            "a.js"
        );
        let win = watch(&mut locks, "a.js", None, Some("WIN"));
        assert_eq!(win.expect("a row"), "a.js@WIN");
    }
    // A second one of the same asset is named; its asset stays unless named.
    for asset in [Some("WIN"), None] {
        watch(&mut locks, "a.js", Some("tight"), asset).expect("a row");
    }
    locks.set_inputs("tight", &most(2), false).expect("its own");
    let on = |id: &str, asset: Option<&str>| (id.to_owned(), asset.map(str::to_owned));
    let expected = [
        on("a.js", None),
        on("a.js@WIN", Some("WIN")),
        on("tight", Some("WIN")),
    ];
    assert_eq!(rows(&locks), expected);
    assert_eq!(rows(&open(&path)), expected);
    let refused = watch(&mut locks, "b.js", Some("tight"), None);
    assert!(matches!(refused, Err(WatchRefusal::RowTaken(_))));
    // Moved: its name is taken by a row on another asset now.
    locks.trades("WDO");
    watch(&mut locks, "a.js", Some("a.js@WIN"), Some("WDO")).expect("moved");
    let refused = watch(&mut locks, "a.js", None, Some("WIN"));
    assert_eq!(refused.expect("the other row of WIN"), "tight");
    assert!(locks.stop("tight", false).expect("saves"));
    let refused = watch(&mut locks, "a.js", None, Some("WIN"));
    assert!(matches!(refused, Err(WatchRefusal::RowTaken(_))));
}
