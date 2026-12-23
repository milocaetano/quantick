//! The journal is read beside the frame, and what is on screen stays until
//! the newer read lands.

use std::collections::BTreeSet;
use std::path::Path;
use std::time::{Duration, Instant};

use quantick_engine::civil::TzOffset;
use quantick_paper::pnl::PnlReader;
use quantick_paper::report::ledger_state::SessionPress;
use quantick_paper::report::scope::ReportRequest;
use quantick_paper::report::sessions::SessionKey;
use quantick_paper::report::snapshot::ReportEnv;
use quantick_sim::history;
use quantick_ui_model::paper_report::{Intent, LedgerIntent};

use super::ReportState;

const TZ: TzOffset = TzOffset::new(0);

fn env(dir: &Path) -> ReportEnv<'_> {
    ReportEnv {
        symbol: "X",
        dir,
        session_journal_paths: &[],
        session_trades: &[],
        session_trade_at: &[],
        session_trade_sources: &[],
        open: None,
        pnl: PnlReader::plain(),
    }
}

/// One saved trade of `symbol`, in a journal file of its own.
fn save_trade(dir: &Path, symbol: &str, file: &str) {
    let folder = dir.join(symbol);
    std::fs::create_dir_all(&folder).unwrap();
    let header = history::write_header(symbol, history::SessionSource::Live);
    let text = header + "1000,2000,long,1,100,105,5,manual,,,,,0,\n";
    std::fs::write(folder.join(file), text).unwrap();
}

fn rows(state: &ReportState) -> (Option<usize>, Option<usize>) {
    (
        state.report().as_ref().map(|history| history.rows.len()),
        (state.history_cache().as_ref()).map(|history| history.rows.len()),
    )
}

/// A frame that paints both surfaces.
fn frame(state: &mut ReportState, env: &ReportEnv<'_>) {
    state.event(Intent::Ledger(LedgerIntent::EnsureLoaded), env);
    state.ensure_report_view(TZ, env.pnl);
}

fn frames_until(state: &mut ReportState, env: &ReportEnv<'_>, wanted: usize) {
    let deadline = Instant::now() + Duration::from_secs(60);
    while rows(state) != (Some(wanted), Some(wanted)) || state.report_reading() {
        assert!(Instant::now() < deadline, "the read never landed");
        std::thread::yield_now();
        frame(state, env);
    }
    state.ensure_report_view(TZ, env.pnl);
}

#[test]
fn what_is_shown_stays_until_the_journal_was_read_again() {
    let scratch = crate::scratch::ScratchDir::new("report-reads");
    let dir = scratch.join("paper");
    save_trade(&dir, "X", "one.csv");
    let env = env(&dir);
    let mut state = ReportState::default();
    state.open(&env);
    assert_eq!(rows(&state), (None, None), "opening waits for no disk");
    assert_eq!(state.empty_headline(), "Reading the saved trades...");
    frames_until(&mut state, &env, 1);

    save_trade(&dir, "X", "two.csv");
    state.journal_changed(&env);
    state.ensure_report_view(TZ, env.pnl);
    assert_eq!(
        rows(&state),
        (Some(1), Some(1)),
        "a close waits for no disk"
    );
    let line = state.scope_line().expect("the old report is still there");
    assert!(line.ends_with(" - updating"), "and says so: {line}");
    state.event(Intent::Ledger(LedgerIntent::EnsureLoaded), &env);
    assert_eq!(state.ledger_caption(), "TRADE - updating");
    frames_until(&mut state, &env, 2);
    let line = state.scope_line().expect("the new report");
    assert!(!line.ends_with(" - updating"), "{line}");
}

#[test]
fn only_the_last_read_asked_for_is_shown() {
    let scratch = crate::scratch::ScratchDir::new("report-last-read");
    let dir = scratch.join("paper");
    save_trade(&dir, "X", "one.csv");
    for file in ["one.csv", "two.csv", "three.csv"] {
        save_trade(&dir, "Y", file);
    }
    let env = env(&dir);
    let mut state = ReportState::default();
    state.open(&env);
    state.finish_reads(&env);
    for symbol in ["Y", "X"] {
        let symbols = BTreeSet::from([symbol.to_owned()]);
        state.event(Intent::Symbols(symbols), &env);
    }
    let deadline = Instant::now() + Duration::from_secs(60);
    while state.report_reading() {
        assert!(Instant::now() < deadline, "the read never landed");
        std::thread::yield_now();
        state.event(Intent::DrainToast, &env);
    }
    assert_eq!(rows(&state).0, Some(1), "X's, the last one asked for");
}

/// A read asked for before the folder or the market changed is not shown.
#[test]
fn a_read_of_the_old_folder_never_lands() {
    let scratch = crate::scratch::ScratchDir::new("report-old-folder");
    let (old, new) = (scratch.join("old/paper"), scratch.join("new/paper"));
    save_trade(&old, "X", "one.csv");
    std::fs::create_dir_all(&new).unwrap();
    let mut state = ReportState::default();
    state.open(&env(&old));
    frame(&mut state, &env(&old));
    state.trades_dir_changed(&env(&new));
    frames_until(&mut state, &env(&new), 0);

    // Nor when nothing asks the new folder after it.
    let mut state = ReportState::default();
    state.open(&env(&old));
    frame(&mut state, &env(&old));
    state.update(Intent::Close);
    state.trades_dir_changed(&env(&new));
    state.finish_reads(&env(&new));
    assert_eq!(rows(&state), (None, None));
}

/// An export or a control call answers from the disk as it is now.
#[test]
fn a_caller_that_needs_the_rows_waits_for_them() {
    let scratch = crate::scratch::ScratchDir::new("report-now");
    let dir = scratch.join("paper");
    save_trade(&dir, "X", "one.csv");
    let env = env(&dir);
    let mut state = ReportState::default();
    frame(&mut state, &env);
    assert_eq!(state.saved_rows(&env).len(), 1);
    save_trade(&dir, "X", "two.csv");
    state.journal_changed(&env);
    assert_eq!(state.saved_rows(&env).len(), 2);
    state.open(&env);
    assert_eq!(state.change(None, TZ, &env).trade_count, 2);
}

/// The ledger's "report" button on the session saved in `file`.
fn session_report(file: &str) -> Intent {
    let session = SessionKey::parse(&format!("X/{file}")).unwrap();
    let request = ReportRequest::Session { session, day: None };
    Intent::Ledger(LedgerIntent::Session(SessionPress::Report(request)))
}

/// A trade closing while a session's report is read does not lose the request.
#[test]
fn a_session_report_asked_for_survives_a_close() {
    let scratch = crate::scratch::ScratchDir::new("report-session-close");
    let dir = scratch.join("paper");
    save_trade(&dir, "X", "one.csv");
    save_trade(&dir, "X", "two.csv");
    let env = env(&dir);
    // Many times: a read that lands before the close proves nothing.
    for round in 0..40 {
        let mut state = ReportState::default();
        if round % 2 == 0 {
            state.open(&env);
            state.finish_reads(&env);
        }
        state.event(session_report("one.csv"), &env);
        state.journal_changed(&env);
        state.finish_reads(&env);
        assert!(state.report_scope_label().is_some(), "round {round}");
        assert!(state.report_open() && !state.report_reading());
    }
}

/// The session lists the trades of the files it is still writing, so a read
/// asked for before one was opened must not list them as saved too.
#[test]
fn a_trade_is_never_listed_twice() {
    let scratch = crate::scratch::ScratchDir::new("report-live-file");
    let dir = scratch.join("paper");
    save_trade(&dir, "X", "one.csv");
    save_trade(&dir, "X", "now.csv");
    let before = env(&dir);
    let live = [dir.join("X").join("now.csv")];
    let since = ReportEnv {
        session_journal_paths: &live,
        ..env(&dir)
    };
    let mut state = ReportState::default();
    state.event(Intent::Ledger(LedgerIntent::EnsureLoaded), &before);
    assert_eq!(state.saved_rows(&since).len(), 1);
}

/// A session report that is refused took the place of the report's own read.
#[test]
fn a_caller_waits_for_the_report_after_a_refused_session() {
    let scratch = crate::scratch::ScratchDir::new("report-refused");
    let dir = scratch.join("paper");
    save_trade(&dir, "X", "one.csv");
    let env = env(&dir);
    let mut state = ReportState::default();
    state.open(&env);
    state.finish_reads(&env);
    save_trade(&dir, "X", "two.csv");
    state.journal_changed(&env);
    state.event(session_report("gone.csv"), &env);
    assert_eq!(state.change(None, TZ, &env).trade_count, 2);
}
