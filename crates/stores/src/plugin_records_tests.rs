use super::*;
use crate::scratch::ScratchDir;

const STORAGE: Storage = Storage {
    one: "remark",
    chars: 20,
    refuses: |key, text| (text == "no").then(|| format!("{key} takes no `no`")),
};

fn open(path: &Path) -> PluginRecords {
    PluginRecords::open(path, "Remarks", STORAGE).expect("it can be read")
}

#[test]
fn a_text_is_written_changed_and_deleted_over_restarts() {
    let dir = ScratchDir::new("plugin-records");
    let path = dir.join(file_name("remarks"));
    let (first, second) = ("a \"quoted\"\r\nline\t\u{e9}", "'''\\");
    assert!(open(&path).kept().is_empty() && !path.exists());
    open(&path).write("WINZ26 10:04", first).expect("kept");
    open(&path).write("b", "other").expect("kept");
    assert_eq!(open(&path).kept()["WINZ26 10:04"], first);
    let was = open(&path).change("WINZ26 10:04", second);
    assert_eq!(was.expect("changed"), first);
    let was = open(&path).delete("WINZ26 10:04");
    assert_eq!(was.expect("deleted"), second);
    let left = open(&path);
    assert_eq!(left.kept().keys().collect::<Vec<_>>(), ["b"]);
    assert_eq!(left.problem(), None);
}

#[test]
fn what_does_not_fit_is_refused_and_changes_nothing() {
    let dir = ScratchDir::new("plugin-records-refused");
    let path = dir.join(file_name("remarks"));
    open(&path).write("a", "kept").expect("kept");
    let before = std::fs::read_to_string(&path).expect("written");
    let (long_key, long) = ("k".repeat(KEY_CHARS + 1), "\u{e9}".repeat(21));
    for (key, text, why) in [
        ("a", "again", "there is a remark under `a` already"),
        ("", "x", "the key is one line"),
        (" b", "x", "the key is one line"),
        ("b\nc", "x", "the key is one line"),
        (
            &long_key,
            "x",
            "the key has 81 characters, and at most 80 fit",
        ),
        ("b", &long, "the text has 21 characters, and at most 20 fit"),
        ("b", "no", "b takes no `no`"),
    ] {
        let refused = open(&path).write(key, text).expect_err(why).to_string();
        assert!(refused.contains(why), "{refused}");
    }
    for refused in [
        open(&path).change("b", "x").expect_err("no b"),
        open(&path).delete("b").expect_err("no b"),
    ] {
        assert_eq!(refused.to_string(), "there is no remark under `b`");
    }
    assert!(open(&path).change("a", "no").is_err());
    assert_eq!(std::fs::read_to_string(&path).expect("there"), before);
}

#[test]
fn the_last_place_is_taken_and_none_past_it() {
    let dir = ScratchDir::new("plugin-records-full");
    let mut full = open(&dir.join(file_name("remarks")));
    let kept = (1..RECORDS).map(|nth| (nth.to_string(), String::new()));
    full.kept = kept.collect();
    full.write("last", "fits").expect("one place is left");
    let refused = full.write("past", "x").expect_err("none is left");
    assert!(refused.to_string().contains("2000 are kept already"));
    full.change("last", "still").expect("a change needs none");
}

/// A folder where the write goes first stops it as a full disk does.
#[test]
fn a_write_the_disk_refuses_is_said_and_what_was_kept_stands() {
    let dir = ScratchDir::new("plugin-records-disk");
    let path = dir.join(file_name("remarks"));
    open(&path).write("a", "kept").expect("kept");
    std::fs::create_dir(dir.join("plugin-remarks.toml.tmp")).expect("in the way");
    for refused in [
        open(&path).write("b", "x"),
        open(&path).change("a", "x").map(|_| ()),
        open(&path).delete("a").map(|_| ()),
    ] {
        let refused = refused.expect_err("the disk refuses");
        assert!(matches!(refused, StoreError::IoContext { .. }));
        let said = refused.to_string();
        assert!(said.contains("the file could not be saved"), "{said}");
    }
    let kept = BTreeMap::from([("a".to_owned(), "kept".to_owned())]);
    assert_eq!(open(&path).kept(), &kept);
}

/// A folder cannot be read as a file, as one another program holds cannot.
#[test]
fn a_file_the_disk_does_not_let_be_read_is_no_empty_one_and_stays() {
    let dir = ScratchDir::new("plugin-records-busy");
    let path = dir.join(file_name("remarks"));
    std::fs::create_dir(&path).expect("in the way");
    let refused = PluginRecords::open(&path, "Remarks", STORAGE).map(|_| ());
    let said = refused.expect_err("not readable").to_string();
    assert!(said.starts_with("Remarks could not be read"), "{said}");
    assert!(path.is_dir());
}

#[test]
fn a_damaged_file_is_kept_aside_and_said_and_a_newer_one_is_left_alone() {
    for (name, text, aside) in [
        ("emptied", "", true),
        ("cut", "version = 1\n[records]\na = \"he", true),
        ("cut early", "version = 1\n", true),
        ("misspelt", "version = 1\n[recordz]\na = \"x\"\n", true),
        ("no header", "version = 1\na = \"x\"\n", true),
        ("newer", "version = 2\n", false),
    ] {
        let dir = ScratchDir::new("plugin-records-damaged");
        let path = dir.join(file_name("remarks"));
        std::fs::write(&path, text).expect("writes");
        assert!(open(&path).kept().is_empty(), "{name}");
        // Said by every later call too, not by the first alone.
        let problem = open(&path).problem().expect(name);
        assert!(problem.starts_with("Remarks not restored"), "{problem}");
        for refused in [open(&path).change("a", "x"), open(&path).delete("a")] {
            let refused = refused.expect_err("none is there").to_string();
            assert_eq!(refused, format!("there is no remark under `a`; {problem}"));
        }
        let written = open(&path).write("a", "new");
        let at = if aside {
            written.expect("its place is free");
            dir.join("plugin-remarks.toml.unreadable-1")
        } else {
            let refused = written.expect_err("not over it");
            assert_eq!(refused.to_string(), problem);
            path
        };
        assert_eq!(std::fs::read_to_string(at).expect("there"), text, "{name}");
    }
}
