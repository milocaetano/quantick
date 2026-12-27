use super::*;
use crate::scratch::ScratchDir;

fn lock(script: &str) -> SavedLock {
    SavedLock {
        script: script.to_owned(),
        source: "lock(\"A \\\"title\\\"\", {}, () => {\r\n\treturn '''\u{e9}''';\n});\n".to_owned(),
        inputs: vec![
            SavedInput::Int(3),
            SavedInput::Float(0.5),
            SavedInput::Bool(true),
            SavedInput::Str("a\nb".to_owned()),
        ],
    }
}

#[test]
fn the_text_and_the_inputs_read_back_as_they_were() {
    let dir = ScratchDir::new("watched-locks");
    let path = dir.join(FILE);
    let (file, none) = WatchedLocksFile::open(&path);
    assert!(none.is_empty() && file.problem().is_none());
    assert!(!path.exists(), "nothing is written until a lock is watched");
    for locks in [vec![lock("a.js"), lock("b.js")], vec![]] {
        file.save(&locks).expect("saves");
        assert_eq!(WatchedLocksFile::open(&path).1, locks);
    }
}

#[test]
fn a_newer_file_is_neither_read_nor_written() {
    let dir = ScratchDir::new("watched-locks-newer");
    let path = dir.join(FILE);
    let text = "version = 2\nsomething = \"else\"\n";
    std::fs::write(&path, text).expect("writes");
    let (file, locks) = WatchedLocksFile::open(&path);
    assert!(locks.is_empty());
    let problem = file.problem().expect("it is said");
    assert!(problem.contains("a newer quantick wrote it"), "{problem}");
    for locks in [vec![lock("a.js")], vec![]] {
        let refused = file.save(&locks).expect_err("not over it");
        assert_eq!(refused.to_string(), problem);
    }
    let kept = std::fs::read_to_string(&path).expect("still there");
    assert_eq!(kept, text);
}

#[test]
fn a_damaged_file_is_set_aside_and_said() {
    let dir = ScratchDir::new("watched-locks-damaged");
    let path = dir.join(FILE);
    std::fs::write(&path, "version = 1\n[[locks]]\nscript = 3\n").expect("writes");
    let (file, locks) = WatchedLocksFile::open(&path);
    assert!(locks.is_empty() && file.problem().is_some());
    file.save(&[lock("a.js")]).expect("its place is free");
    let aside = dir.join("watched-locks.toml.unreadable-1");
    assert!(aside.exists());
}
