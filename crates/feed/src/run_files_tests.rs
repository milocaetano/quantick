use super::*;
use crate::scratch::ScratchDir;

/// 2026-12-26T14:30:05.123Z.
const START: i64 = 1_798_295_405_123;

/// Start run `n`, a second after the one before it.
fn open(folder: &Path, n: u32) -> (RunFiles, String) {
    let (run, _log, stamp) = open_capped(folder, n, MAX_PART_BYTES);
    (run, stamp)
}

fn open_capped(folder: &Path, n: u32, max_part_bytes: u64) -> (RunFiles, RunLog, String) {
    let stamp = stamp(START + i64::from(n) * 1_000, n);
    let (run, log) =
        RunFiles::open(folder, stamp.clone(), None, max_part_bytes).expect("the log opens");
    (run, log, stamp)
}

/// A part that two of [`write_lines`]'s lines fill.
const TINY: u64 = 20;

fn write_lines(log: &mut RunLog, lines: std::ops::Range<u32>) {
    for n in lines {
        log.write_line(format!("line {n:04}\n").as_bytes());
    }
}

fn parts(folder: &Path, stamp: &str) -> Vec<u32> {
    logs(folder).remove(stamp).into_iter().flatten().collect()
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
    assert!(RunFiles::open(&file, stamp(START, 1), None, MAX_PART_BYTES).is_none());
}

#[test]
fn a_full_log_goes_on_in_a_new_part_and_only_the_newest_parts_stay() {
    let logs = ScratchDir::new("run-files-parts");
    let (_run, mut log, stamp) = open_capped(logs.path(), 1, TINY);
    write_lines(&mut log, 0..2);
    assert_eq!(parts(logs.path(), &stamp), [1], "full, not over");
    write_lines(&mut log, 2..3);
    assert_eq!(parts(logs.path(), &stamp), [1, 2]);
    assert_eq!(log_name(&stamp, 2), format!("quantick-{stamp}.2.log"));
    write_lines(&mut log, 3..9);
    assert_eq!(parts(logs.path(), &stamp), [3, 4, 5]);
    let kept: String = (3..=5)
        .map(|part| fs::read_to_string(logs.path().join(log_name(&stamp, part))).unwrap())
        .collect();
    assert_eq!(
        kept,
        "line 0004\nline 0005\nline 0006\nline 0007\nline 0008\n"
    );

    log.write_line(&[b'x'; 50]);
    log.write_line(b"after\n");
    assert_eq!(
        parts(logs.path(), &stamp),
        [5, 6, 7],
        "a line longer than a part has one of its own"
    );
}

#[test]
fn a_part_that_cannot_be_opened_leaves_the_log_in_the_one_it_has() {
    let logs = ScratchDir::new("run-files-part-refused");
    let (_run, mut log, stamp) = open_capped(logs.path(), 1, TINY);
    let taken = logs.path().join(log_name(&stamp, 2));
    fs::create_dir(&taken).unwrap();
    write_lines(&mut log, 0..4);
    assert_eq!(
        log_text(logs.path(), &stamp),
        "line 0000\nline 0001\nline 0002\nline 0003\n"
    );
    fs::remove_dir(&taken).unwrap();
    write_lines(&mut log, 4..5);
    assert_eq!(fs::read_to_string(&taken).unwrap(), "line 0004\n");
}

#[test]
fn runs_are_counted_not_parts_and_a_running_copy_keeps_every_part() {
    let logs = ScratchDir::new("run-files-part-prune");
    let (_running, mut log, running) = open_capped(logs.path(), 0, TINY);
    write_lines(&mut log, 0..6);
    let mut ended = Vec::new();
    for n in 1..=10 {
        let (run, mut log, stamp) = open_capped(logs.path(), n, TINY);
        write_lines(&mut log, 0..6);
        run.finish();
        ended.push(stamp);
    }
    // The twelfth run with a log: the two oldest are past the ten kept.
    let _last = open(logs.path(), 11);
    assert_eq!(parts(logs.path(), &running), [1, 2, 3], "still running");
    assert!(parts(logs.path(), &ended[0]).is_empty(), "every part goes");
    for stamp in &ended[1..] {
        assert_eq!(parts(logs.path(), stamp), [1, 2, 3], "{stamp}");
    }
}

#[test]
fn a_crash_is_told_by_the_last_part_of_its_log() {
    let logs = ScratchDir::new("run-files-part-crash");
    let (run, mut log, crashed) = open_capped(logs.path(), 1, TINY);
    write_lines(&mut log, 0..3);
    run.note("stuck", START);
    drop((run, log));
    let (_next, next) = open(logs.path(), 2);
    let last = log_name(&crashed, 2);
    assert_eq!(
        fs::read_to_string(logs.path().join(&last)).unwrap(),
        "line 0002\n20261226T143005.123Z quantick: stuck\n",
        "a note goes to the part being written"
    );
    assert_eq!(
        log_text(logs.path(), &next),
        format!("quantick: the run logged in {last} ended without a clean exit\n")
    );
}
