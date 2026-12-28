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
        counts: false,
    }
}

fn counting(script: &str) -> SavedLock {
    SavedLock {
        counts: true,
        ..lock(script)
    }
}

#[test]
fn the_text_and_the_inputs_read_back_as_they_were() {
    let dir = ScratchDir::new("watched-locks");
    let path = dir.join(FILE);
    let (file, none) = WatchedLocksFile::open(&path);
    assert!(none == Kept::default() && file.problem().is_none());
    assert!(!path.exists(), "nothing is written until a lock is watched");
    let today = CountsToday {
        date: "2026-12-28".to_owned(),
        by_agent: true,
        locks: vec![counting("a.js")],
    };
    // Written as version 1, which older builds read, until a lock counts.
    let cases = [
        (vec![lock("a.js"), lock("b.js")], None, 1),
        (vec![lock("a.js"), counting("b.js")], None, 2),
        (vec![lock("a.js")], Some(today), 2),
        (vec![], None, 1),
    ];
    for (locks, today, version) in cases {
        file.save(&locks, today.as_ref()).expect("saves");
        let kept = Kept {
            locks,
            today,
            lost: false,
        };
        assert_eq!(WatchedLocksFile::open(&path).1, kept);
        let text = std::fs::read_to_string(&path).expect("written");
        assert!(text.contains(&format!("version = {version}")), "{text}");
        assert_eq!(dir.join(COUNTING_FILE).exists(), version == 2);
    }
}

#[test]
fn a_list_lost_while_a_lock_counted_says_so() {
    type Lose = fn(&Path);
    let losses: [(&str, Lose); 3] = [
        ("deleted", |path| std::fs::remove_file(path).expect("goes")),
        ("emptied", |path| std::fs::write(path, "").expect("writes")),
        ("from a newer build", |path| {
            std::fs::write(path, "version = 9\n").expect("writes");
        }),
    ];
    for (name, lose) in losses {
        for (locks, lost) in [(vec![counting("a.js")], true), (vec![lock("a.js")], false)] {
            let dir = ScratchDir::new("watched-locks-lost");
            let path = dir.join(FILE);
            let file = WatchedLocksFile::open(&path).0;
            file.save(&locks, None).expect("saves");
            lose(&path);
            let kept = WatchedLocksFile::open(&path).1;
            assert!(kept.locks.is_empty(), "{name}");
            assert_eq!(kept.lost, lost, "{name}");
        }
    }
}

#[test]
fn a_newer_file_is_neither_read_nor_written() {
    let dir = ScratchDir::new("watched-locks-newer");
    let path = dir.join(FILE);
    let text = "version = 3\nsomething = \"else\"\n";
    std::fs::write(&path, text).expect("writes");
    let (file, locks) = WatchedLocksFile::open(&path);
    assert!(locks.locks.is_empty() && !locks.lost);
    let problem = file.problem().expect("it is said");
    assert!(problem.contains("a newer quantick wrote it"), "{problem}");
    for locks in [vec![lock("a.js")], vec![]] {
        let refused = file.save(&locks, None).expect_err("not over it");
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
    assert!(locks.locks.is_empty() && file.problem().is_some());
    file.save(&[lock("a.js")], None).expect("its place is free");
    let aside = dir.join("watched-locks.toml.unreadable-1");
    assert!(aside.exists());
}
