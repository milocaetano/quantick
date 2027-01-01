//! Conversion of invented tapes.

use std::ffi::OsString;

use super::*;

/// 2026-03-10 09:00:00.000 BRT.
const OPEN: i64 = 1_773_144_000_000;

fn scratch(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("cedro-replay-{name}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    dir
}

fn tape(root: &Path, date: &str, text: &str) {
    let dir = root.join(date);
    fs::create_dir_all(&dir).unwrap();
    fs::write(dir.join("WINJ26.tape"), text).unwrap();
}

fn print(offset: i64, price: u32, qty: u32, side: &str, id: u32) -> String {
    format!("P;{};{price};{qty};{side};{id};1\n", OPEN + offset)
}

fn ask(dirs: &TapeDirs, out: &Path, extra: &[&str]) -> Result<Vec<ReplayAnswer>, Failure> {
    let base: [OsString; 4] = [
        "--symbol".into(),
        "winj26".into(),
        "--out".into(),
        out.into(),
    ];
    let args = base
        .iter()
        .map(|a| a.to_string_lossy().into_owned())
        .chain(extra.iter().map(|a| (*a).to_owned()));
    let today = CivilDate::new(2026, 3, 11).unwrap();
    answer(&request(args)?, dirs, today)
}

fn dirs(root: &Path) -> TapeDirs {
    TapeDirs {
        dir: root.join("tapes"),
        old: Some(root.join("old")),
    }
}

#[test]
fn a_day_is_converted_with_side_time_gaps_and_without_torn_or_repeated_prints() {
    let root = scratch("day");
    let dirs = dirs(&root);
    let first = print(250, 100, 2, "b", 10);
    let text = [
        first.clone(),
        print(1_000, 99, 1, "u", 11),
        print(1_000, 99, 1, "u", 12),
        format!("G;{};{}\n", OPEN + 1_000, OPEN + 60_000),
        print(60_000, 101, 3, "u", 13),
        print(61_000, 101, 4, "s", 14),
        first.clone(),
        // Torn: still being written.
        format!("P;{};102;5;b;15;1", OPEN + 62_000),
    ]
    .concat();
    tape(&dirs.dir, "20260310", &text);
    tape(dirs.old.as_deref().unwrap(), "20260310", &first);
    let out = root.join("out");

    let answers = ask(
        &dirs,
        &out,
        &["--day", "2026-03-10", "--context-sessions", "2"],
    )
    .unwrap();

    let file = out.join("WINJ26").join("2026-03-10.csv");
    assert_eq!(
        answers,
        [
            ReplayAnswer::Context {
                sessions: 0,
                complete: false
            },
            ReplayAnswer::Progress {
                trades: 5,
                bytes: None,
                total_bytes: None
            },
            ReplayAnswer::Done { tape: file.clone() },
        ]
    );
    let expected = format!(
        "# quantick-replay 1\n# symbol=WINJ26\n# timezone=-03:00\n\
         # side_source=venue_flags+tick_rule\n# source=Cedro day tape recorded on this computer\n\
         # gap={},{}\nDate,Time,Price,Volume,Side\n\
         2026-03-10,09:00:00.250,100,2,B\n\
         2026-03-10,09:00:01.000,99,1,S\n\
         2026-03-10,09:00:01.000,99,1,S\n\
         2026-03-10,09:01:00.000,101,3,B\n\
         2026-03-10,09:01:01.000,101,4,S\n",
        OPEN + 1_000,
        OPEN + 60_000
    );
    assert_eq!(fs::read_to_string(file).unwrap(), expected);
    // Read only: nothing moved, added or repaired.
    assert_eq!(
        fs::read_to_string(dirs.dir.join("20260310/WINJ26.tape")).unwrap(),
        text
    );
    assert_eq!(fs::read_dir(dirs.dir.join("20260310")).unwrap().count(), 1);
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn earlier_days_give_minute_candles_and_today_is_not_offered() {
    let root = scratch("context");
    let dirs = dirs(&root);
    let day_before = -DAY_MS;
    let earlier = [
        print(day_before, 100, 2, "b", 1),
        print(day_before + 1_000, 105, 1, "b", 2),
        print(day_before + 2_000, 98, 4, "s", 3),
    ]
    .concat();
    tape(dirs.old.as_deref().unwrap(), "20260309", &earlier);
    tape(&dirs.dir, "20260310", &print(0, 100, 1, "b", 4));
    tape(&dirs.dir, "20260311", &print(DAY_MS, 100, 1, "b", 5));
    let out = root.join("out");

    let days = ask(&dirs, &out, &["--probe"]).unwrap();
    let [ReplayAnswer::Days { days, .. }] = days.as_slice() else {
        panic!("not a list of days: {days:?}");
    };
    let named: Vec<&str> = days.iter().map(|d| d.day.as_str()).collect();
    assert_eq!(named, ["2026-03-09", "2026-03-10"]);
    ask(&dirs, &out, &["--day", "2026-03-11"]).expect_err("today's day was served");

    ask(
        &dirs,
        &out,
        &["--day", "2026-03-10", "--context-sessions", "1"],
    )
    .unwrap();
    let folder = out.join("WINJ26");
    let context = fs::read_to_string(folder.join("2026-03-10.context.csv")).unwrap();
    assert!(context.contains("# complete=false\n"), "{context}");
    assert!(
        context.ends_with("Trades\n2026-03-09,09:00:00.000,100,105,98,98,7,3\n"),
        "{context}"
    );
    // No hole recorded is not a checked day.
    let day = fs::read_to_string(folder.join("2026-03-10.csv")).unwrap();
    assert!(!day.contains("gap="), "{day}");
    assert!(day.contains("# side_source=venue_flags\n"), "{day}");
    fs::remove_dir_all(root).unwrap();
}
