// The journal's home: a folder switch retargets the next close and leaves
// written files in place, and the saved-history reader leaves out this
// session's own files, even after a switch to replay ends the tape session.

use quantick_sim::history::{self, SessionSource};

use super::tests::{account, plain_env, print};
use super::*;
use crate::report::{LoadedHistory, journals};
use crate::scratch::ScratchDir;

/// One journaled round trip under `dir`, closing at 105.
fn closed_round_trip(dir: &ScratchDir, symbol: &str) -> PaperAccount {
    let mut account = account(dir, symbol);
    account.seed(&print(0, 100));
    account.market(Side::Buy, Decimal::from(100), Bracket::none(), &plain_env());
    account.on_trade(&print(1, 100));
    let events = account.dispatch(Command::ClosePosition);
    account.handle_events(events);
    account.on_trade(&print(2, 105));
    assert!(account.journal_path().is_some(), "the close journaled");
    account
}

/// The chart symbol's saved history as the ledger reads it: through the
/// account's own report env, so the exclude list is the one it hands over.
fn ledger_history(account: &PaperAccount) -> LoadedHistory {
    let env = account.report_env();
    journals::load(env.dir, Some(env.symbol), env.session_journal_paths)
}

#[test]
fn switching_the_trades_dir_retargets_the_next_close_and_keeps_written_files() {
    let dir_a = ScratchDir::new("home-dir-a");
    let dir_b = ScratchDir::new("home-dir-b");
    let mut account = closed_round_trip(&dir_a, "SWITCHX");
    let _ = account.take_toast();

    assert!(account.set_trades_dir(dir_b.path().to_path_buf()));
    assert_eq!(account.trades_dir(), dir_b.path());
    assert!(
        account.journal_path().is_none(),
        "the next close opens a new session file under B"
    );
    assert!(account.peek_toast().is_some(), "the switch is never silent");
    assert!(
        dir_a.path().join("SWITCHX").exists(),
        "files already written stay where they are"
    );
}

/// The saved history reads every file except the live session's own (its
/// trades are already in the simulator), and remembers each row's symbol.
#[test]
fn saved_history_excludes_the_live_session_file() {
    let dir = ScratchDir::new("home-ledger");
    let account = closed_round_trip(&dir, "LEDGX");

    // An earlier session's file, written by hand beside the live one.
    let trade = ClosedTrade {
        entry_agg_id: Some(1),
        exit_agg_id: Some(2),
        mae_points: Some(Decimal::ZERO),
        mfe_points: Some(Decimal::from(5)),
        ..ClosedTrade::new(
            Side::Sell,
            Decimal::ONE,
            Decimal::from(200),
            Decimal::from(195),
            10,
            20,
        )
    };
    let mut text = history::write_header("LEDGX", SessionSource::Live);
    text.push_str(&history::write_trade(&trade));
    std::fs::write(dir.path().join("LEDGX").join("20200101-000000.csv"), text)
        .expect("the earlier session file writes");

    let loaded = ledger_history(&account);
    assert_eq!(
        loaded.rows.len(),
        1,
        "the live session's file is excluded, the earlier one loads"
    );
    assert_eq!(loaded.rows[0].symbol, "LEDGX");
    assert_eq!(loaded.rows[0].trade, trade);
    assert_eq!(loaded.rows[0].source, Some(SessionSource::Live));
}

/// Closing live, then flipping to replay (what a same-symbol replay open
/// does) must keep the live file excluded, or every trade counts twice in
/// the totals and the export.
#[test]
fn a_switch_to_replay_keeps_the_live_file_excluded() {
    let dir = ScratchDir::new("home-retarget");
    let mut account = closed_round_trip(&dir, "DUPX");
    let live = account.journal_path().expect("journaled").to_path_buf();

    account.set_session_source(SessionSource::Replay);
    let _ = account.reset_timeline();

    assert_eq!(account.session_journal_paths(), [live].as_slice());
    assert_eq!(
        journals::load(dir.path(), Some("DUPX"), &[]).rows.len(),
        1,
        "the live file holds the close"
    );
    assert!(
        ledger_history(&account).rows.is_empty(),
        "the session's own files stay excluded across the retarget"
    );
}
