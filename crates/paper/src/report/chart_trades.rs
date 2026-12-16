//! The journaled round trips a chart paints beside its session's: one
//! market's earlier sessions, read back once and again only when told.
//!
//! Contract: [`JournaledTrades::follow`] reads the journals of the account's
//! market at most once per change: when nothing is held, or when the folder or
//! the market moved. [`JournaledTrades::follow_account`] also reads again once
//! the host's journal generation moved, which the host moves on every journal
//! write, edit or import it hears of. The rows are the ledger's own
//! ([`super::journals::load`]), so a ledger pick ([`ChartPick`]) names one of
//! them by its session and trade. The broker files this session still writes
//! are held apart ([`JournaledTrades::session_broker_rows`]): those trades
//! closed in this session, and only their journal holds them. Owner: this
//! crate; the paint that reads the rows is `quantick_session::trade_scene`.
//!
//! Only the market's name ties a row to a chart: the journal records no feed,
//! so two feeds quoting one symbol share their journaled trades.

use std::path::PathBuf;

use super::HistoryRow;
use super::sessions::{SessionKey, TradeRef};
use super::snapshot::ReportEnv;

/// The ledger row the chart highlights.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChartPick<'a> {
    /// A row of this session, by its index in the session's closes.
    Session(usize),
    /// A journaled row, by its session file and its place in that file.
    Journaled(&'a SessionKey, TradeRef),
}

/// Why a named ledger pick picked nothing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PickRefusal {
    /// No tab holds a Trades ledger.
    NoLedger,
    /// The ledger holds no such row: no close of this session at that
    /// index, or no loaded journaled trade with that session and place.
    UnknownTrade,
}

/// One market's journaled round trips, oldest close first.
#[derive(Default)]
pub struct JournaledTrades {
    read: Option<Read>,
    generation: u64,
}

struct Read {
    dir: PathBuf,
    symbol: String,
    rows: Vec<HistoryRow>,
    session_broker: Vec<HistoryRow>,
}

impl JournaledTrades {
    /// What the last read found of earlier sessions; empty before one.
    #[must_use]
    pub fn rows(&self) -> &[HistoryRow] {
        self.read.as_ref().map_or(&[], |read| read.rows.as_slice())
    }

    /// The broker trades this session closed, read from the files it writes.
    #[must_use]
    pub fn session_broker_rows(&self) -> &[HistoryRow] {
        (self.read.as_ref()).map_or(&[], |read| read.session_broker.as_slice())
    }

    /// The journal changed: the next [`Self::follow`] reads again.
    pub fn forget(&mut self) {
        self.read = None;
    }

    /// [`Self::follow`] for `account`'s market and the broker files it writes,
    /// forgetting what it held first when the journal `generation` moved.
    pub fn follow_account(&mut self, account: &crate::PaperAccount, generation: u64) -> bool {
        if std::mem::replace(&mut self.generation, generation) != generation {
            self.forget();
        }
        self.follow(
            &account.report_env(),
            account.session_broker_journal_paths(),
        )
    }

    /// Read the journals of `env`'s market, leaving out the simulator files
    /// this session still writes (their trades are in memory) and holding
    /// apart the rows of `session_broker`, the broker files it writes. Reads
    /// only when nothing is held for this folder and market; a blank market
    /// reads nothing. Answers whether it read.
    pub fn follow(&mut self, env: &ReportEnv<'_>, session_broker: &[PathBuf]) -> bool {
        let (dir, symbol) = (env.dir, env.symbol);
        let held =
            (self.read.as_ref()).is_some_and(|read| read.dir == dir && read.symbol == symbol);
        if held {
            return false;
        }
        let rows = if symbol.is_empty() {
            Vec::new()
        } else {
            super::journals::load(dir, Some(symbol), env.session_journal_paths).rows
        };
        let keys: Vec<_> = (session_broker.iter())
            .filter_map(|path| SessionKey::of(dir, path))
            .collect();
        let (session_broker, rows) = rows
            .into_iter()
            .partition(|row| row.session.as_ref().is_some_and(|key| keys.contains(key)));
        self.read = Some(Read {
            dir: dir.to_owned(),
            symbol: symbol.to_owned(),
            rows,
            session_broker,
        });
        true
    }
}

#[cfg(test)]
#[path = "chart_trades_tests.rs"]
mod tests;
