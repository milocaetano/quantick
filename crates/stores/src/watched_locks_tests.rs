use super::*;
use crate::scratch::ScratchDir;

fn lock(script: &str) -> SavedLock {
    SavedLock {
        script: script.to_owned(),
        names: ["n", "x", "on", "text"].map(str::to_owned).to_vec(),
        source: "lock(\"A \\\"title\\\"\", {}, () => {\r\n\treturn '''\u{e9}''';\n});\n".to_owned(),
        inputs: vec![
            SavedInput::Int(3),
            SavedInput::Float(0.5),
            SavedInput::Bool(true),
            SavedInput::Str("a\nb".to_owned()),
        ],
        unset: vec!["x".to_owned()],
        counts: false,
        assets: BTreeMap::new(),
    }
}

fn by_asset(script: &str) -> SavedLock {
    let own = BTreeMap::from([("n".to_owned(), SavedInput::Int(1))]);
    SavedLock {
        assets: BTreeMap::from([("WIN".to_owned(), own)]),
        ..counting(script)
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
        agent: Vec::new(),
        agent_locks: Vec::new(),
        agent_until: None,
        locks: vec![counting("a.js")],
    };
    let of_a_whole_lock = CountsToday {
        agent_locks: vec!["a.js".to_owned()],
        agent_until: Some(DayEnd {
            date: "2026-12-28".to_owned(),
            ms: 1_798_502_400_000,
        }),
        ..today.clone()
    };
    let of_an_agent = CountsToday {
        agent: [None, Some("WIN".to_owned())]
            .map(|asset| AgentInput {
                script: "a.js".to_owned(),
                asset,
                name: "n".to_owned(),
            })
            .to_vec(),
        ..today.clone()
    };
    let of_one_asset = CountsToday {
        locks: vec![by_asset("a.js")],
        ..today.clone()
    };
    // Written as version 1, which older builds read, until a lock counts, and as
    // version 2 until an asset has a value of its own.
    let cases = [
        (vec![lock("a.js"), lock("b.js")], None, 1),
        (vec![lock("a.js"), counting("b.js")], None, 2),
        (vec![lock("a.js")], Some(today), 2),
        (vec![counting("a.js"), by_asset("b.js")], None, 3),
        (vec![lock("a.js")], Some(of_one_asset), 3),
        (vec![counting("a.js")], Some(of_an_agent), 3),
        (vec![lock("a.js")], Some(of_a_whole_lock), 4),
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
        assert_eq!(dir.join(COUNTING_FILE).exists(), version >= 2);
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
    let text = "version = 5\nsomething = \"else\"\n";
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

#[test]
fn a_list_from_before_names_reads_and_is_the_same_lock() {
    let dir = ScratchDir::new("watched-locks-unnamed");
    let path = dir.join(FILE);
    let unnamed = SavedLock {
        names: Vec::new(),
        unset: Vec::new(),
        ..counting("a.js")
    };
    let file = WatchedLocksFile::open(&path).0;
    file.save(std::slice::from_ref(&unnamed), None)
        .expect("saves");
    let text = std::fs::read_to_string(&path).expect("written");
    assert!(
        !text.contains("names") && !text.contains("unset"),
        "as an older build wrote it: {text}"
    );
    let kept = WatchedLocksFile::open(&path).1.locks;
    assert_eq!(kept, [unnamed]);
    assert!(kept[0].same(&counting("a.js")));
    for other in [lock("a.js"), counting("b.js"), by_asset("a.js")] {
        assert!(!kept[0].same(&other), "{other:?}");
    }
}
