use super::*;
use crate::scratch::ScratchDir;

/// 2026-12-26T14:30:05.123Z.
const START: i64 = 1_798_295_405_123;

/// Start run `n`, a second after the one before it.
fn open(folder: &Path, n: u32) -> (RunFiles, String) {
    let stamp = stamp(START + i64::from(n) * 1_000, n);
    let (run, _log) = RunFiles::open(folder, stamp.clone(), None).expect("the log opens");
    (run, stamp)
}

fn log_text(folder: &Path, stamp: &str) -> String {
    fs::read_to_string(path(folder, LOG, stamp)).unwrap()
}

#[test]
fn a_stamp_reads_back_and_sorts_by_start_time() {
    let first = stamp(START, 4242);
    assert_eq!(first, "20261226T143005.123Z-4242");
    assert!(is_stamp(&first));
    assert!(first < stamp(START + 1, 7), "a later run sorts after");
    for foreign in ["", "notes", "20261226T143005.123Z-", "20261226Z-1"] {
        assert!(!is_stamp(foreign), "{foreign:?}");
    }
}

#[test]
fn the_newest_ten_are_kept_and_nothing_else_is_touched() {
    let logs = ScratchDir::new("run-files-prune");
    let foreign = logs.write("quantick-notes.log", "mine");
    let (still_running, oldest) = open(logs.path(), 0);
    let mut stamps = Vec::new();
    for n in 1..=12 {
        let (run, stamp) = open(logs.path(), n);
        logs.write(name(CRASH, &stamp), "a report");
        run.finish();
        stamps.push(stamp);
    }
    // The start after the last report prunes the reports too.
    let (_last, last) = open(logs.path(), 13);
    stamps.push(last);

    let kept = super::stamps(logs.path(), LOG);
    assert_eq!(kept.first(), Some(&oldest), "a running copy keeps its log");
    assert_eq!(kept[1..], stamps[stamps.len() - KEPT..]);
    let reports = super::stamps(logs.path(), CRASH);
    assert_eq!(reports, stamps[2..12], "the newest ten reports");
    assert!(foreign.exists());
    drop(still_running);
}

#[test]
fn only_a_run_that_ended_without_finishing_is_reported_and_once() {
    let logs = ScratchDir::new("run-files-marker");
    let marker = |stamp: &str| path(logs.path(), MARKER, stamp);

    let (first, first_stamp) = open(logs.path(), 1);
    assert!(marker(&first_stamp).exists());
    let (second, second_stamp) = open(logs.path(), 2);
    assert_eq!(
        log_text(logs.path(), &second_stamp),
        "",
        "a copy still running is not a crash"
    );
    assert!(marker(&first_stamp).exists(), "and keeps its marker");
    second.finish();
    assert!(!marker(&second_stamp).exists(), "a clean exit removes it");
    drop(second);

    // Letting go of the lock without finishing is what a crash looks like.
    drop(first);
    let (third, third_stamp) = open(logs.path(), 3);
    assert_eq!(
        log_text(logs.path(), &third_stamp),
        format!(
            "quantick: the run logged in quantick-{first_stamp}.log ended without a clean exit\n"
        )
    );
    assert!(!marker(&first_stamp).exists());
    let (_fourth, fourth_stamp) = open(logs.path(), 4);
    assert_eq!(log_text(logs.path(), &fourth_stamp), "", "told once");
    drop(third);
}

#[test]
fn a_folder_that_cannot_be_made_leaves_the_run_without_files() {
    let scratch = ScratchDir::new("run-files-refused");
    let file = scratch.write("logs", "a file where the folder goes");
    assert!(RunFiles::open(&file, stamp(START, 1), None).is_none());
}
