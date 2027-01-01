use super::*;

use crate::scratch::ScratchDir;

const GOOD: &str = "\
# quantick-replay 1
# symbol=WINJ26
# timezone=-03:00
Date,Time,Price,Bid,Ask,Volume,Side
2026-03-16,10:00:00.000,182035,182030,182035,12,B
";

#[test]
fn finds_sessions_in_instrument_sub_folders() {
    let scratch = ScratchDir::new("subfolders");
    scratch.write("WINJ26/20260316.csv", GOOD);
    scratch.write("WINJ26/20260317.csv", GOOD);

    let library = scan(scratch.path());
    assert_eq!(library.sessions.len(), 2);
    assert_eq!(library.symbols(), ["WINJ26"]);
    assert_eq!(library.sessions[0].label(), "WINJ26 · 2026-03-16");
    assert_eq!(library.sessions[1].label(), "WINJ26 · 2026-03-17");
    assert!(library.sessions[0].has_quotes);
    assert!(library.problems.is_empty(), "{:?}", library.problems);
}

#[test]
fn finds_flat_files_named_symbol_date() {
    let scratch = ScratchDir::new("flat");
    scratch.write("WINJ26-20260316.csv", GOOD);

    let library = scan(scratch.path());
    assert_eq!(library.sessions.len(), 1);
    assert_eq!(library.sessions[0].symbol, "WINJ26");
}

#[test]
fn sessions_are_listed_in_a_stable_order() {
    let scratch = ScratchDir::new("order");
    scratch.write("WDO/20260317.csv", GOOD);
    scratch.write("WDO/20260316.csv", GOOD);
    scratch.write("WINJ26/20260316.csv", GOOD);

    let first = scan(scratch.path());
    let second = scan(scratch.path());
    assert_eq!(first, second);
    let dates: Vec<String> = first
        .sessions
        .iter()
        .map(|s| format!("{}/{}", s.symbol, s.date.unwrap().label()))
        .collect();
    // `# symbol=WINJ26` in the file wins over the folder name, so both WDO
    // files report WINJ26 here; the point is the order is deterministic.
    assert_eq!(dates.len(), 3);
    assert!(dates.windows(2).all(|w| w[0] <= w[1]), "{dates:?}");
}

#[test]
fn a_missing_folder_is_reported_not_silently_empty() {
    let library = scan(Path::new("does/not/exist/anywhere"));
    assert!(library.is_empty());
    assert_eq!(library.problems[0].kind, ProblemKind::FolderMissing);
    assert!(library.problems[0].kind.is_fatal());
}

#[test]
fn an_empty_folder_says_what_it_expected() {
    let scratch = ScratchDir::new("empty");
    let library = scan(scratch.path());
    assert_eq!(library.problems[0].kind, ProblemKind::NoSessions);
    assert!(library.problems[0].advice().contains(".csv"));
}

#[test]
fn raw_recordings_point_at_the_importer() {
    let scratch = ScratchDir::new("ndjson");
    scratch.write(
        "mt5_orderflow_20260316.ndjson",
        "{\"event_type\":\"tick\"}\n",
    );

    let library = scan(scratch.path());
    assert!(library.is_empty());
    let problem = library
        .problems
        .iter()
        .find(|p| p.kind == ProblemKind::NeedsImport)
        .expect("needs-import problem");
    assert!(problem.advice().contains("import_mt5_ndjson"));
    assert_eq!(problem.subject(), "mt5_orderflow_20260316.ndjson");
}

#[test]
fn a_context_file_is_neither_a_session_nor_a_complaint() {
    let scratch = ScratchDir::new("context-passed-over");
    scratch.write("WINQ26/20260316.csv", GOOD);
    scratch.write(
        "WINQ26/20260316.context.csv",
        "# interval_ms=60000\nDate,Time,Open,High,Low,Close,Volume\n",
    );

    let library = scan(scratch.path());
    assert_eq!(
        library.sessions.len(),
        1,
        "the day is listed once, not twice"
    );
    assert!(
        library.problems.is_empty(),
        "a context file is not the user's mistake: {:?}",
        library.problems
    );
}

/// Read from the folder on every scan, never remembered: a tape whose
/// run-up was never written says so until the run-up is there.
#[test]
fn a_session_knows_whether_its_run_up_sits_beside_it() {
    let scratch = ScratchDir::new("run-up-beside");
    scratch.write("WINQ26/20260316.csv", GOOD);
    let has_context = |scratch: &ScratchDir| scan(scratch.path()).sessions[0].has_context;
    assert!(!has_context(&scratch), "a tape alone");
    scratch.write(
        "WINQ26/20260316.context.csv",
        "# interval_ms=60000\nDate,Time,Open,High,Low,Close,Volume\n",
    );
    assert!(has_context(&scratch), "a fresh scan sees the run-up");
}

#[test]
fn a_malformed_csv_is_reported_with_its_reason() {
    let scratch = ScratchDir::new("malformed");
    scratch.write("WINJ26/20260316.csv", "Date,Time,Price,Volume\n1,2,3,4\n");

    let library = scan(scratch.path());
    assert!(library.is_empty());
    // The file's own reason is the whole message — no generic "nothing here"
    // line on top of it.
    assert_eq!(library.problems.len(), 1);
    let problem = &library.problems[0];
    assert_eq!(
        problem.kind,
        ProblemKind::BadFormat(FormatErrorKind::MissingColumn)
    );
    assert!(problem.detail.contains("Side"), "{}", problem.detail);
    assert!(problem.advice().contains("Side"));
}

#[test]
fn undeclared_timezone_and_unknown_day_come_back_as_notes() {
    let scratch = ScratchDir::new("notes");
    scratch.write(
        "WINJ26/session-one.csv",
        "Date,Time,Price,Volume,Side,Note\n2026-03-16,10:00:00,1,1,B,x\n",
    );

    let library = scan(scratch.path());
    let session = &library.sessions[0];
    assert!(session.date.is_none());
    assert_eq!(session.notes.len(), 4, "{:?}", session.notes);
    assert!(session.notes.iter().any(|n| n.contains("UTC")));
    assert!(session.notes.iter().any(|n| n == "holes not checked"));
    assert!(session.notes.iter().any(|n| n.contains("Note")));
    assert!(session.notes.iter().any(|n| n.contains("YYYYMMDD")));
}

#[test]
fn the_scan_does_not_descend_past_instrument_folders() {
    let scratch = ScratchDir::new("depth");
    scratch.write("WINJ26/nested/deeper/20260316.csv", GOOD);

    let library = scan(scratch.path());
    assert!(library.is_empty(), "{:?}", library.sessions);
}

#[test]
fn a_folder_listing_more_names_than_its_cap_is_cut_and_says_so() {
    let scratch = ScratchDir::new("name-cap");
    for day in ["20260316.csv", "20260317.csv", "20260318.csv"] {
        scratch.write(day, GOOD);
    }
    let budget = Budget {
        left: MAX_SCANNED_ENTRIES,
        folder_names: 2,
        cut: false,
    };
    let library = scan_bounded(scratch.path(), budget);
    assert_eq!(library.sessions.len(), 2, "only the names read are scanned");
    assert!(library.is_truncated());
}

#[test]
fn the_scan_stops_at_its_entry_cap_and_says_so() {
    // Each instrument folder counts as an entry, like each file in it.
    let rows: [(&str, &[&str], usize, usize, bool); 4] = [
        (
            "flat, under the cap",
            &["20260316.csv", "20260317.csv"],
            2,
            2,
            false,
        ),
        (
            "flat, over the cap",
            &["20260316.csv", "20260317.csv", "20260318.csv"],
            2,
            2,
            true,
        ),
        (
            "nested, under the cap",
            &["WINJ26/20260316.csv", "WINJ26/20260317.csv"],
            3,
            2,
            false,
        ),
        (
            "nested, over the cap",
            &["WINJ26/20260316.csv", "WINJ26/20260317.csv"],
            2,
            1,
            true,
        ),
    ];
    for (row, files, cap, sessions, truncated) in rows {
        let scratch = ScratchDir::new("entry-cap");
        for file in files {
            scratch.write(file, GOOD);
        }
        let library = scan_within(scratch.path(), cap);
        assert_eq!(library.sessions.len(), sessions, "{row}");
        let kept = library.sessions.iter().map(SessionEntry::file_name);
        let newest = files.iter().rev().take(sessions).rev();
        assert!(
            kept.eq(newest.map(|file| file.rsplit('/').next().unwrap().to_owned())),
            "{row}: the cut keeps the newest days"
        );
        assert_eq!(library.is_truncated(), truncated, "{row}");
        let flagged = library
            .problems
            .iter()
            .filter(|problem| problem.kind == ProblemKind::ScanTruncated);
        assert_eq!(
            flagged.count(),
            usize::from(truncated),
            "{row}: one coded problem"
        );
        if truncated {
            assert_eq!(library.problems[0].kind.code(), "scan_truncated", "{row}");
            assert!(
                !library.problems[0].kind.is_fatal(),
                "{row}: the rest still plays"
            );
            assert!(
                library.problems[0].path.is_none(),
                "{row}: about the folder"
            );
        }
    }
}

#[test]
fn size_labels_scale_with_the_file() {
    let entry = |bytes: u64| SessionEntry {
        path: PathBuf::from("x.csv"),
        symbol: "X".into(),
        date: None,
        size_bytes: bytes,
        timezone: UtcOffset::UTC,
        timezone_declared: false,
        side_source: None,
        has_quotes: false,
        notes: Vec::new(),
        provider: None,
        has_context: false,
        holed: false,
    };
    assert_eq!(entry(512).size_label(), "512 B");
    assert_eq!(entry(2048).size_label(), "2 kB");
    assert_eq!(entry(15 * 1024 * 1024).size_label(), "15.0 MB");
}

#[test]
fn saved_days_are_matched_by_provider_and_symbol() {
    let scratch = ScratchDir::new("providers");
    // The layout before providers had folders, then two providers of one symbol.
    scratch.write("WINJ26/2026-03-16.csv", GOOD);
    scratch.write("alpha/WINJ26/2026-03-16.csv", GOOD);
    scratch.write("beta/WINJ26/2026-03-17.csv", GOOD);
    let library = scan(scratch.path());
    assert_eq!(library.sessions.len(), 3, "{:?}", library.problems);
    for (provider, day, found) in [
        ("alpha", "2026-03-16", Some("alpha/WINJ26/2026-03-16.csv")),
        ("beta", "2026-03-16", Some("WINJ26/2026-03-16.csv")),
        ("beta", "2026-03-17", Some("beta/WINJ26/2026-03-17.csv")),
        ("alpha", "2026-03-17", None),
        ("", "2026-03-17", Some("beta/WINJ26/2026-03-17.csv")),
    ] {
        let entry = library.day(provider, "WINJ26", day);
        let expected = found.map(|file| scratch.path().join(file));
        assert_eq!(
            entry.map(|entry| &entry.path),
            expected.as_ref(),
            "{provider} {day}"
        );
    }
}
