//! What a run that dies leaves in its data folder, seen from outside: each
//! run is a child process, this binary again, under a scratch
//! `QUANTICK_DATA_DIR`.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::path::Path;
use std::process::{Command, Output};

use quantick_feed::log_sink;
use quantick_shell_runtime::{operator_home, paper_home};
use quantick_stores::launch_env::LaunchEnv;

quantick_test_support::scratch!();

/// How the child ends. Unset in a normal test run, where the child does
/// nothing.
const ENDING: &str = "RUN_LOG_CHILD_ENDING";
const PANIC: &str = "the child panicked on purpose";
const UNCLEAN: &str = "ended without a clean exit";

/// The child: the launch root's steps up to the subscriber, one line, an end.
#[test]
fn child_run() {
    let Ok(ending) = std::env::var(ENDING) else {
        return;
    };
    let env = LaunchEnv::capture(|name| std::env::var_os(name));
    assert!(env.paths.data_dir.is_some(), "never the real data folder");
    operator_home::install_at_launch(&env, std::env::var_os);
    log_sink::install_subscriber(false, paper_home::logs_dir(), Some("abc123"));
    tracing::info!(target: "quantick::app", "the child is up");
    match ending.as_str() {
        "panic" => panic!("{PANIC}"),
        "abort" => std::process::abort(),
        _ => log_sink::drain_before_exit(),
    }
}

fn run_child(data: &Path, ending: &str) -> Output {
    Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "child_run", "--nocapture"])
        .env(ENDING, ending)
        .env("QUANTICK_DATA_DIR", data)
        .env_remove("RUST_LOG")
        .env_remove("NO_COLOR")
        .env_remove("RUST_BACKTRACE")
        .output()
        .unwrap()
}

/// The names of the files in the run's log folder with this extension.
fn files(data: &Path, extension: &str) -> Vec<String> {
    std::fs::read_dir(data.join("logs"))
        .unwrap()
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .filter(|name| name.ends_with(extension))
        .collect()
}

fn read(data: &Path, name: &str) -> String {
    std::fs::read_to_string(data.join("logs").join(name)).unwrap()
}

#[test]
fn a_panic_leaves_a_log_and_a_crash_report() {
    let data = ScratchDir::new("run-log-panic");
    let child = run_child(data.path(), "panic");
    assert!(!child.status.success());
    let console = String::from_utf8_lossy(&child.stderr);
    assert!(
        console.contains(PANIC),
        "the console still says it: {console}"
    );
    assert!(!console.contains("crash-"), "and nothing new: {console}");

    let (logs, reports) = (files(data.path(), ".log"), files(data.path(), ".txt"));
    let ([log], [report]) = (&logs[..], &reports[..]) else {
        panic!("one log and one report: {logs:?} {reports:?}");
    };
    let stamp = log.strip_prefix("quantick-").unwrap();
    let stamp = stamp.strip_suffix(".log").unwrap();
    assert_eq!(report, &format!("crash-{stamp}.txt"));

    let text = read(data.path(), log);
    let up = text
        .find("INFO quantick::app: the child is up")
        .expect("the line before it, without colour codes");
    let panicked = text.find(PANIC).expect("the panic itself");
    assert!(up < panicked, "in order: {text}");

    let text = read(data.path(), report);
    for part in [
        PANIC,
        env!("CARGO_PKG_VERSION"),
        "commit abc123",
        "thread: ",
        "run_log.rs:",
        "backtrace:\n",
    ] {
        assert!(text.contains(part), "{part:?} is missing: {text}");
    }
}

#[test]
fn an_abort_is_reported_by_the_next_start_alone() {
    let data = ScratchDir::new("run-log-abort");
    assert!(!run_child(data.path(), "abort").status.success());
    let aborted = files(data.path(), ".log");
    let [aborted] = &aborted[..] else {
        panic!("one log: {aborted:?}");
    };
    assert!(files(data.path(), ".txt").is_empty(), "no hook ran");
    assert_eq!(files(data.path(), ".marker").len(), 1);

    let next = run_child(data.path(), "clean");
    assert!(next.status.success());
    let console = String::from_utf8_lossy(&next.stderr);
    assert!(
        !console.contains(UNCLEAN),
        "only the log says it: {console}"
    );
    assert!(files(data.path(), ".marker").is_empty(), "a clean exit");
    assert!(run_child(data.path(), "clean").status.success());

    let reported: Vec<String> = files(data.path(), ".log")
        .iter()
        .flat_map(|log| {
            let text = read(data.path(), log);
            text.lines().map(str::to_owned).collect::<Vec<_>>()
        })
        .filter(|line| line.contains(UNCLEAN))
        .collect();
    assert_eq!(
        reported,
        [format!("quantick: the run logged in {aborted} {UNCLEAN}")]
    );
}
