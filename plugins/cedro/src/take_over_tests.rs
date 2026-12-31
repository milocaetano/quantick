use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::Instant;

use super::{TapeDirs, bring, bring_dir, config_file, copies, copy_whole, tape_dirs};
use crate::tape_journal::TapeJournal;
use crate::time::CivilDate;

/// A plugin folder and a data folder of one test, removed when dropped.
struct Folders {
    root: PathBuf,
    old: PathBuf,
    new: PathBuf,
}

impl Folders {
    fn new() -> Self {
        static NEXT: AtomicU32 = AtomicU32::new(0);
        let n = NEXT.fetch_add(1, Ordering::Relaxed);
        let root = std::env::temp_dir().join(format!("cedro-take-{}-{n}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let old = root.join("plugin").join("tapes");
        let new = root.join("data").join("tapes");
        fs::create_dir_all(&old).expect("old folder");
        fs::create_dir_all(&new).expect("new folder");
        Self { root, old, new }
    }
}

impl Drop for Folders {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

const DAY: &str = "20261215";

fn lines(ids: &[u32]) -> String {
    ids.iter()
        .map(|id| format!("P;{id};100;1;b;{id};1\n"))
        .collect()
}

fn record(dir: &Path, day: &str, symbol: &str, ids: &[u32]) -> PathBuf {
    let path = dir.join(day).join(format!("{symbol}.tape"));
    fs::create_dir_all(path.parent().expect("day")).expect("day folder");
    fs::write(&path, lines(ids)).expect("recording");
    path
}

fn journal(dir: &Path, old: Option<PathBuf>) -> TapeJournal {
    let dirs = TapeDirs {
        dir: dir.to_path_buf(),
        old,
    };
    TapeJournal::open(dirs, Instant::now())
}

/// The distinct print ids `symbol`'s recording of [`DAY`] reads as.
fn ids(journal: &mut TapeJournal, symbol: &str) -> Vec<u32> {
    let date = CivilDate::new(2026, 12, 15).expect("date");
    let mut ids: Vec<u32> = journal
        .load(date, symbol)
        .expect("load")
        .prints
        .iter()
        .map(|p| p.trade_id.as_deref().expect("id").parse().expect("number"))
        .collect();
    ids.sort_unstable();
    ids.dedup();
    ids
}

fn files_under(dir: &Path) -> usize {
    fs::read_dir(dir).map_or(0, |entries| {
        entries
            .map(|entry| entry.expect("entry").path())
            .map(|path| if path.is_dir() { files_under(&path) } else { 1 })
            .sum()
    })
}

#[test]
fn every_recording_survives_the_plugin_folder_being_replaced() {
    let folders = Folders::new();
    for day in 1..=9 {
        record(&folders.old, &format!("2026120{day}"), "WINFUT", &[day]);
        record(&folders.old, &format!("2026120{day}"), "WDOFUT", &[day]);
    }
    record(&folders.old, DAY, "WINZ26", &[1, 2, 3]);

    drop(journal(&folders.new, Some(folders.old.clone())));
    assert_eq!(files_under(&folders.old), 19, "nothing is removed");
    assert_eq!(files_under(&folders.new), 19);
    fs::remove_dir_all(folders.root.join("plugin")).expect("replace the plugin folder");

    let mut after = journal(&folders.new, Some(folders.old.clone()));
    assert_eq!(files_under(&folders.new), 19, "nothing is pruned");
    assert_eq!(ids(&mut after, "WINZ26"), [1, 2, 3]);
}

#[test]
fn a_take_over_stopped_half_way_finishes_at_the_next_start() {
    let folders = Folders::new();
    let done = record(&folders.old, DAY, "WINFUT", &[1]);
    record(&folders.old, DAY, "WDOFUT", &[2]);
    bring(&done, &folders.new.join(DAY).join("WINFUT.tape")).expect("first file");
    // What a copy stopped part way leaves behind.
    fs::write(folders.new.join(DAY).join("WDOFUT.tape.partial-1"), "P;").expect("partial");

    for start in ["second", "third"] {
        let mut open = journal(&folders.new, Some(folders.old.clone()));
        assert_eq!(ids(&mut open, "WINFUT"), [1], "{start}");
        assert_eq!(ids(&mut open, "WDOFUT"), [2], "{start}");
    }
    assert_eq!(files_under(&folders.new), 3, "no start adds a second copy");
}

#[test]
fn the_same_recording_in_both_places_keeps_both() {
    // Name, what the data folder holds, the plugin folder's, the files left after.
    let rows: [(&str, &[u32], &[u32], usize); 4] = [
        ("identical", &[1, 2], &[1, 2], 1),
        ("data is ahead", &[1, 2, 3], &[1, 2], 1),
        ("folder is ahead", &[1], &[1, 2], 2),
        ("they differ", &[3, 4], &[1, 2], 2),
    ];
    for (row, kept, old, files) in rows {
        let folders = Folders::new();
        let kept_file = record(&folders.new, DAY, "WINFUT", kept);
        record(&folders.old, DAY, "WINFUT", old);
        let mut union: Vec<u32> = kept.iter().chain(old).copied().collect();
        union.sort_unstable();
        union.dedup();
        for _ in 0..2 {
            let mut open = journal(&folders.new, Some(folders.old.clone()));
            assert_eq!(ids(&mut open, "WINFUT"), union, "{row}");
        }
        assert_eq!(
            fs::read_to_string(&kept_file).expect("kept"),
            lines(kept),
            "{row}: never overwritten"
        );
        assert_eq!(copies(&kept_file).len(), files, "{row}");
        fs::remove_dir_all(folders.root.join("plugin")).expect("replace");
        assert_eq!(
            ids(&mut journal(&folders.new, None), "WINFUT"),
            union,
            "{row}"
        );
    }
}

#[test]
fn a_file_that_cannot_be_moved_is_still_read_where_it_is() {
    let folders = Folders::new();
    record(&folders.old, DAY, "WINFUT", &[1, 2]);
    // A file where the day folder should be: nothing can be put inside it.
    fs::write(folders.new.join(DAY), "in the way").expect("block");

    let mut open = journal(&folders.new, Some(folders.old.clone()));
    assert_eq!(ids(&mut open, "WINFUT"), [1, 2]);
}

#[cfg(windows)]
#[test]
fn a_file_another_process_holds_is_taken_over_once_it_lets_go() {
    use std::os::windows::fs::OpenOptionsExt;

    let folders = Folders::new();
    let held = record(&folders.old, DAY, "WINFUT", &[1]);
    record(&folders.old, DAY, "WDOFUT", &[2]);
    let lock = fs::OpenOptions::new()
        .read(true)
        .share_mode(0)
        .open(&held)
        .expect("lock");
    let mut open = journal(&folders.new, Some(folders.old.clone()));
    assert_eq!(ids(&mut open, "WDOFUT"), [2], "the others are not held up");
    drop(lock);
    drop(open);

    drop(journal(&folders.new, Some(folders.old.clone())));
    fs::remove_dir_all(folders.root.join("plugin")).expect("replace");
    assert_eq!(ids(&mut journal(&folders.new, None), "WINFUT"), [1]);
}

#[test]
fn a_copy_is_used_where_a_link_cannot_be_made() {
    let folders = Folders::new();
    let old = record(&folders.old, DAY, "WINFUT", &[1]);
    let new = folders.new.join("copy.tape");
    copy_whole(&old, &new).expect("copy");
    assert_eq!(fs::read_to_string(&new).expect("copy"), lines(&[1]));
    assert!(copy_whole(&old, &new).is_err(), "never over a file");
    bring_dir(&folders.old.join("missing"), &folders.new);
}

#[test]
fn the_named_tape_folder_wins_then_the_data_folder() {
    let folders = Folders::new();
    let data = folders.root.join("data");
    let program = folders.root.join("plugin");
    let dirs = |named: Option<&str>, data: Option<&Path>| {
        tape_dirs(named.map(Into::into), data, Some(&program)).expect("a folder")
    };
    let place = |dir: &Path, old: Option<&Path>| TapeDirs {
        dir: dir.to_path_buf(),
        old: old.map(Path::to_path_buf),
    };
    assert_eq!(
        dirs(Some("mine"), Some(&data)),
        place(Path::new("mine"), None)
    );
    assert_eq!(
        dirs(None, Some(&data)),
        place(&folders.new, Some(&folders.old))
    );
    assert_eq!(
        dirs(None, None),
        place(&folders.old, None),
        "older quantick"
    );
}

#[test]
fn a_config_file_in_the_plugin_folder_is_kept_for_the_next_version() {
    let folders = Folders::new();
    let data = folders.root.join("data");
    let program = folders.root.join("plugin");
    let beside = program.join("config.toml");
    let kept = data.join("config.toml");
    let read = |named: Option<&Path>| {
        config_file(named.map(Path::to_path_buf), Some(&data), Some(&program))
    };
    assert_eq!(read(None), None);

    fs::write(&beside, "first").expect("config");
    assert_eq!(read(Some(&beside)), Some(beside.clone()), "--config wins");
    assert_eq!(fs::read_to_string(&kept).expect("kept"), "first");

    // A new file under the same name, as an editor or a new version writes it.
    fs::remove_file(&beside).expect("remove");
    fs::write(&beside, "second").expect("config");
    let _ = read(Some(&beside));
    assert_eq!(fs::read_to_string(&kept).expect("kept"), "second");
    assert_eq!(
        fs::read_to_string(data.join("config.toml.1")).expect("earlier"),
        "first"
    );

    fs::remove_dir_all(&program).expect("replace");
    assert_eq!(read(None), Some(kept));
}
