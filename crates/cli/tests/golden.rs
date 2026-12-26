//! The binary run on the committed fixtures, its stdout diffed against the
//! goldens (the one place CI checks them), and its refusals: a nonzero exit with the reason on
//! stderr and nothing on stdout.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::path::PathBuf;
use std::process::{Command, Output};

fn fixture(name: &str) -> String {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures")
        .join(name)
        .display()
        .to_string()
}

fn cli(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_quantick-cli"))
        .args(args)
        .output()
        .expect("the binary runs")
}

fn golden(name: &str) -> String {
    std::fs::read_to_string(fixture(name)).expect("a committed golden")
}

/// Each row: the command, then the golden its stdout must equal byte for byte.
#[test]
fn every_subcommand_reproduces_its_golden() {
    let trades = fixture("trades.csv");
    let session = fixture("session.csv");
    let rows: [(&[&str], &str); 3] = [
        (&[&trades, "tick:3"], "tick3_golden.csv"),
        (&["replay", &session, "tick:3"], "replay_tick3_golden.csv"),
        (
            &["control", "chart.summary", &session, "tick:3"],
            "control_chart_summary_golden.json",
        ),
    ];
    for (args, expected) in rows {
        let out = cli(args);
        assert!(out.status.success(), "{args:?} must succeed: {out:?}");
        assert_eq!(
            String::from_utf8_lossy(&out.stdout),
            golden(expected),
            "{args:?} drifted from {expected}"
        );
    }
}

/// The kind comes from the engine's registry, so a rule the engine learns is a rule here:
/// Renko cuts the engine's own ProfitChart bricks.
#[test]
fn a_renko_rule_cuts_the_engines_golden_bricks() {
    let engine = |name: &str| {
        PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../engine/tests/fixtures")
            .join(name)
    };
    let tape = engine("renko_win_50r_trades.csv").display().to_string();
    let out = cli(&[&tape, "renko:50"]);
    assert!(out.status.success(), "{out:?}");
    let expected = std::fs::read_to_string(engine("renko_win_50r_expected.csv")).expect("bricks");
    let bars = |csv: &str| quantick_engine::fixture::parse_bars(csv).expect("a bars CSV");
    assert_eq!(
        quantick_engine::golden::diff_bars(
            &bars(&expected),
            &bars(&String::from_utf8_lossy(&out.stdout))
        ),
        None
    );
}

#[test]
fn a_bad_call_exits_nonzero_with_the_reason_on_stderr_only() {
    let session = fixture("session.csv");
    let rows: [(&[&str], &str); 5] = [
        (
            &["control", "chart.nope", &session, "tick:3"],
            "available: chart.summary",
        ),
        (&["replay", &session, "tick:0"], "bar rule"),
        (
            &["replay", "no-such-file.csv", "tick:3"],
            "no-such-file.csv",
        ),
        (&["replay"], "usage"),
        (&[], "usage"),
    ];
    for (args, reason) in rows {
        let out = cli(args);
        assert_eq!(out.status.code(), Some(2), "{args:?} must exit 2");
        assert!(out.stdout.is_empty(), "{args:?} printed to stdout");
        let stderr = String::from_utf8_lossy(&out.stderr);
        assert!(stderr.contains(reason), "{args:?}: stderr was {stderr}");
    }
}

#[test]
fn help_lists_every_subcommand() {
    let out = cli(&["--help"]);
    let text = String::from_utf8_lossy(&out.stdout);
    assert!(out.status.success());
    for word in ["replay", "control", "<trades.csv>"] {
        assert!(text.contains(word), "help names {word}: {text}");
    }
}

/// The first line says how the sides were decided, so a delta over inferred
/// sides is never read as the venue's.
#[test]
fn replay_labels_where_the_aggressor_sides_came_from() {
    let rows = [
        ("session.csv", "side_source=venue_flags"),
        ("session_inferred.csv", "side_source=tick_rule"),
    ];
    for (file, label) in rows {
        let out = cli(&["replay", &fixture(file), "tick:3"]);
        let text = String::from_utf8_lossy(&out.stdout);
        let first = text.lines().next().unwrap_or_default();
        assert!(first.ends_with(label), "{file}: first line was {first}");
    }
}

/// A file named like a subcommand is reached as `./replay`.
#[test]
fn a_file_named_like_a_subcommand_is_passed_with_a_path() {
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR"));
    std::fs::copy(fixture("trades.csv"), dir.join("replay")).expect("copy the fixture");
    let out = Command::new(env!("CARGO_BIN_EXE_quantick-cli"))
        .current_dir(&dir)
        .args(["./replay", "tick:3"])
        .output()
        .expect("the binary runs");
    assert_eq!(
        String::from_utf8_lossy(&out.stdout),
        golden("tick3_golden.csv")
    );
    let bare = cli(&["replay", "tick:3"]);
    assert_eq!(
        bare.status.code(),
        Some(2),
        "the bare word is the subcommand"
    );
}

/// A name guessed from the folder is not the file's symbol.
#[test]
fn a_file_without_a_symbol_header_reads_unknown() {
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("NOTASYMBOL");
    std::fs::create_dir_all(&dir).expect("a scratch folder");
    let text = std::fs::read_to_string(fixture("session.csv")).expect("the fixture");
    let bare: String = text
        .lines()
        .filter(|l| !l.starts_with("# symbol="))
        .map(|l| format!("{l}\n"))
        .collect();
    let file = dir.join("tape.csv");
    std::fs::write(&file, bare).expect("write the tape");
    let out = cli(&["replay", &file.display().to_string(), "tick:3"]);
    let text = String::from_utf8_lossy(&out.stdout);
    assert!(text.starts_with("# symbol=unknown "), "{text}");
}

#[test]
fn help_lists_the_registry_capabilities_and_rule_kinds() {
    let text = String::from_utf8_lossy(&cli(&["--help"]).stdout).into_owned();
    for word in [
        "chart.summary",
        "tick",
        "dollar",
        "imbalance",
        "renko",
        "time:1000",
    ] {
        assert!(text.contains(word), "help names {word}: {text}");
    }
}
