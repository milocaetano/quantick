use std::path::{Path, PathBuf};

use quantick_engine::Side;
use quantick_sim::history::{self, SessionSource};
use quantick_trading::ClosedTrade;
use rust_decimal::Decimal;

use super::JournaledTrades;
use crate::PaperAccount;
use crate::scratch::ScratchDir;

/// One session file of `symbol` under `dir`, closing one trade at `close_ms`.
fn session(dir: &Path, symbol: &str, file: &str, source: SessionSource, close_ms: i64) {
    let path = dir
        .join(symbol)
        .join(format!("{file}.{}", history::FILE_EXTENSION));
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    let trade = ClosedTrade::new(
        Side::Buy,
        Decimal::ONE,
        Decimal::from(100),
        Decimal::from(105),
        close_ms - 1000,
        close_ms,
    );
    let text = history::write_header(symbol, source) + &history::write_trade(&trade);
    std::fs::write(&path, text).unwrap();
}

/// Ask, read and hold, as the host does. Answers whether it read.
fn follow(
    journaled: &mut JournaledTrades,
    account: &PaperAccount,
    broker: &[PathBuf],
    generation: u64,
) -> bool {
    let read = journaled.wanted(&account.report_env(), broker, generation);
    let asked = read.is_some();
    if let Some(read) = read {
        journaled.install(read.run());
    }
    asked
}

fn closes(journaled: &JournaledTrades) -> Vec<(i64, Option<SessionSource>)> {
    let rows = journaled.rows().iter();
    rows.map(|row| (row.trade.closed_ms, row.source)).collect()
}

/// The account's market, read once and again only once the generation or the
/// market moves; a blank market reads nothing.
#[test]
fn a_market_is_read_once_until_its_journal_or_the_market_moves() {
    let scratch = ScratchDir::new("chart-trades");
    let dir = scratch.path();
    session(dir, "WIN", "a", SessionSource::Live, 10_000);
    session(dir, "WIN", "b", SessionSource::Replay, 20_000);
    session(dir, "PETR4", "a", SessionSource::Live, 40_000);
    let mut account = PaperAccount::with_trades_dir(dir.to_path_buf());
    let mut journaled = JournaledTrades::default();
    follow(&mut journaled, &account, &[], 0);
    assert!(journaled.rows().is_empty(), "a blank market reads nothing");
    account.set_symbol("WIN");
    assert!(follow(&mut journaled, &account, &[], 0));
    let both = [
        (10_000, Some(SessionSource::Live)),
        (20_000, Some(SessionSource::Replay)),
    ];
    assert_eq!(closes(&journaled), both, "oldest close first");
    session(dir, "WIN", "c", SessionSource::Live, 50_000);
    let again = follow(&mut journaled, &account, &[], 0);
    assert!(!again, "held until told");
    let read = journaled.wanted(&account.report_env(), &[], 1);
    let read = read.expect("the generation moved");
    assert_eq!(closes(&journaled), both, "held while it is read again");
    journaled.install(read.run());
    assert_eq!(journaled.rows().len(), 3, "the new file is read");
    account.set_symbol("PETR4");
    let read = journaled.wanted(&account.report_env(), &[], 1);
    let read = read.expect("another market");
    assert!(closes(&journaled).is_empty(), "never another market's");
    journaled.install(read.run());
    assert_eq!(closes(&journaled), [(40_000, Some(SessionSource::Live))]);
}

/// The broker files this session writes hold its own trades: they are kept
/// apart from the earlier sessions' rows, still named by their journal row.
#[test]
fn this_sessions_broker_files_are_held_apart() {
    let scratch = ScratchDir::new("chart-trades-broker");
    let paper = scratch.path().join("paper");
    let broker = crate::report::journals::broker_dir(&paper);
    let broker_mode = SessionSource::Broker(quantick_trading::TradeMode::Unknown);
    session(&broker, "WIN", "old", broker_mode, 10_000);
    session(&broker, "WIN", "now", broker_mode, 20_000);
    let mut account = PaperAccount::with_trades_dir(paper);
    account.set_symbol("WIN");
    let now = broker
        .join("WIN")
        .join(format!("now.{}", history::FILE_EXTENSION));
    let mut journaled = JournaledTrades::default();
    assert!(follow(&mut journaled, &account, &[now], 0));
    assert_eq!(closes(&journaled), [(10_000, Some(broker_mode))]);
    let session_rows = journaled.session_broker_rows();
    assert_eq!(session_rows.len(), 1, "this session's file");
    assert_eq!(session_rows[0].trade.closed_ms, 20_000);
    assert!(
        session_rows[0]
            .session
            .as_ref()
            .is_some_and(|key| key.is_broker())
    );
}
