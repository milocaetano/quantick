use super::*;
use crate::scratch::ScratchDir;

fn lock(script: &str) -> SavedLock {
    SavedLock {
        id: script.to_owned(),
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
        asset: None,
    }
}

fn on_win(script: &str) -> SavedLock {
    SavedLock {
        id: format!("{script}@WIN"),
        asset: Some("WIN".to_owned()),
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
        agent: vec![AgentInput {
            script: "a.js".to_owned(),
            name: "n".to_owned(),
        }],
        ..today.clone()
    };
    // Always version 5, which older builds leave alone; the marker while one counts.
    let cases = [
        (vec![lock("a.js"), lock("b.js")], None, false),
        (vec![lock("a.js"), counting("b.js")], None, true),
        (vec![lock("a.js")], Some(today), true),
        (vec![counting("a.js"), on_win("a.js")], None, true),
        (vec![counting("a.js")], Some(of_an_agent), true),
        (vec![lock("a.js")], Some(of_a_whole_lock), true),
        (vec![], None, false),
    ];
    for (locks, today, marked) in cases {
        file.save(&locks, today.as_ref(), Default::default())
            .expect("saves");
        let kept = Kept {
            locks,
            today,
            lost: false,
            held: Default::default(),
        };
        assert_eq!(WatchedLocksFile::open(&path).1, kept);
        let text = std::fs::read_to_string(&path).expect("written");
        assert!(text.contains("version = 5"), "{text}");
        assert_eq!(dir.join(COUNTING_FILE).exists(), marked);
    }
}

/// Numbers that look random and are the same in every run.
fn roll(seed: &mut u64, below: u64) -> u64 {
    *seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
    (*seed >> 33) % below
}

/// The values a row of an old list was asked with on `asset`, by input name.
fn asked(old: &toml::Table, asset: &str) -> BTreeMap<String, toml::Value> {
    let list = |key: &str| old.get(key).and_then(toml::Value::as_array).cloned();
    let names = list("names").unwrap_or_default();
    let mut values: BTreeMap<_, _> = (names.iter().zip(list("inputs").unwrap_or_default()))
        .map(|(name, value)| (name.as_str().expect("a name").to_owned(), value))
        .collect();
    let own = old.get("assets").and_then(|assets| assets.get(asset));
    for (name, value) in own.and_then(toml::Value::as_table).into_iter().flatten() {
        values.insert(name.clone(), value.clone());
    }
    values
}

#[test]
fn an_old_list_asks_no_order_less_once_it_is_rows() {
    const ASSETS: [&str; 3] = ["BTC", "WDO", "WIN"];
    const NAMES: [&str; 3] = ["most", "few", "on"];
    let mut seed = 23;
    for case in 0..2_000 {
        let mut locks = Vec::new();
        for at in 0..1 + roll(&mut seed, 3) {
            let mut text = format!(
                "[[locks]]\nscript = \"{at}.js\"\nsource = \"text {at}\"\ncounts = {}\n",
                roll(&mut seed, 2) == 0
            );
            let value =
                |seed: &mut u64| format!("{{ type = \"int\", value = {} }}", roll(seed, 100));
            let names: Vec<_> = NAMES.iter().filter(|_| roll(&mut seed, 3) > 0).collect();
            let values: Vec<_> = names.iter().map(|_| value(&mut seed)).collect();
            text += &format!("names = {names:?}\ninputs = [{}]\n", values.join(", "));
            text += &format!("unset = {:?}\n", &names[..names.len().min(1)]);
            for asset in ASSETS {
                if roll(&mut seed, 2) > 0 {
                    continue;
                }
                let mut own = Vec::new();
                for name in &names {
                    if roll(&mut seed, 2) == 0 {
                        own.push(format!("{name} = {}", value(&mut seed)));
                    }
                }
                if !own.is_empty() {
                    text += &format!("[locks.assets.{asset}]\n{}\n", own.join("\n"));
                }
            }
            locks.push(text);
        }
        let version = 1 + roll(&mut seed, 4);
        let old = format!("version = {version}\n{}", locks.concat());
        let dir = ScratchDir::new("watched-locks-rows");
        let path = dir.join(FILE);
        std::fs::write(&path, &old).expect("writes");
        let (file, kept) = WatchedLocksFile::open(&path);
        assert!(
            file.problem().is_none(),
            "{case}: {:?}\n{old}",
            file.problem()
        );
        let old: toml::Table = toml::from_str(&old).expect("toml");
        for lock in old["locks"].as_array().expect("locks") {
            let lock = lock.as_table().expect("a lock");
            let by_asset = lock.get("assets").is_some();
            let rows = |asset: Option<&str>| -> Vec<&SavedLock> {
                let own = |row: &&SavedLock| {
                    Some(row.script.as_str()) == lock["script"].as_str()
                        && (row.asset.is_none() || row.asset.as_deref() == asset)
                };
                kept.locks.iter().filter(own).collect()
            };
            // An asset none was set for, and each that could have been.
            for asset in ASSETS.into_iter().chain(["ELSE"]) {
                let wants = asked(lock, asset);
                let same = rows(Some(asset)).into_iter().any(|row| {
                    let got: BTreeMap<_, _> = (row.names.iter())
                        .zip(&row.inputs)
                        .map(|(name, value)| {
                            (name.clone(), toml::Value::try_from(value).expect("a value"))
                        })
                        .collect();
                    let counts = lock["counts"].as_bool();
                    got == wants
                        && Some(row.counts) == counts
                        && Some(row.source.as_str()) == lock["source"].as_str()
                });
                assert!(same, "{case} {asset}: {:?}\n{old}", rows(Some(asset)));
            }
            // With no asset told yet one with values by asset refused: a row of
            // one asset still does.
            let one = kept.locks.iter().any(|row| {
                Some(row.script.as_str()) == lock["script"].as_str() && row.asset.is_some()
            });
            assert_eq!(one, by_asset, "{case}");
        }
    }
}

#[test]
fn what_waits_in_an_old_file_is_rows_too_and_an_agents_change_holds_them() {
    let dir = ScratchDir::new("watched-locks-rows-today");
    let path = dir.join(FILE);
    let lock = |of: &str, assets: &str| {
        format!(
            "[[{of}]]\nscript = \"a.js\"\nsource = \"t\"\nnames = [\"n\"]\n\
             inputs = [{{ type = \"int\", value = 3 }}]\nunset = [\"n\"]\ncounts = true\n{assets}"
        )
    };
    let own = |of: &str| format!("[{of}.assets.WIN]\nn = {{ type = \"int\", value = 9 }}\n");
    let text = format!(
        "version = 3\n{}[today]\ndate = \"2026-12-28\"\nby_agent = true\n\
         agent = [{{ script = \"a.js\", asset = \"WIN\", name = \"n\" }}]\n{}",
        lock("locks", ""),
        lock("today.locks", &own("today.locks")),
    );
    std::fs::write(&path, text).expect("writes");
    let kept = WatchedLocksFile::open(&path).1;
    let ids =
        |locks: &[SavedLock]| -> Vec<String> { locks.iter().map(|lock| lock.id.clone()).collect() };
    let today = kept.today.expect("what waits");
    assert_eq!(ids(&kept.locks), ["a.js"]);
    assert_eq!(ids(&today.locks), ["a.js@WIN", "a.js"]);
    let win = &today.locks[0];
    assert_eq!(win.asset.as_deref(), Some("WIN"));
    assert_eq!(win.inputs, [SavedInput::Int(9)]);
    assert!(win.unset.is_empty(), "set, not the text's default");
    assert_eq!(today.locks[1].inputs, [SavedInput::Int(3)]);
    assert_eq!(today.agent_locks, ["a.js", "a.js@WIN"]);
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
            file.save(&locks, None, Default::default()).expect("saves");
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
    let text = "version = 6\nsomething = \"else\"\n";
    std::fs::write(&path, text).expect("writes");
    let (file, locks) = WatchedLocksFile::open(&path);
    assert!(locks.locks.is_empty() && !locks.lost);
    let problem = file.problem().expect("it is said");
    assert!(problem.contains("a newer quantick wrote it"), "{problem}");
    for locks in [vec![lock("a.js")], vec![]] {
        let refused = file
            .save(&locks, None, Default::default())
            .expect_err("not over it");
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
    file.save(&[lock("a.js")], None, Default::default())
        .expect("its place is free");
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
    file.save(std::slice::from_ref(&unnamed), None, Default::default())
        .expect("saves");
    let text = std::fs::read_to_string(&path).expect("written");
    assert!(
        !text.contains("names") && !text.contains("unset"),
        "as an older build wrote it: {text}"
    );
    let kept = WatchedLocksFile::open(&path).1.locks;
    assert_eq!(kept, [unnamed]);
    assert!(kept[0].same(&counting("a.js")));
    for other in [lock("a.js"), counting("b.js"), on_win("a.js")] {
        assert!(!kept[0].same(&other), "{other:?}");
    }
}
