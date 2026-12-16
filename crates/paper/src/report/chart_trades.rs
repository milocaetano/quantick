//! The journaled round trips a chart paints beside its session's: one
//! market's earlier sessions, read back once and again only when told.
//!
//! Contract: [`JournaledTrades::follow`] reads the journals of the account's
//! market at most once per change: when nothing is held, or when the folder or
//! the market moved. The host calls [`JournaledTrades::forget`] on every
//! journal write, edit or import it hears of. The rows are the ledger's own
//! ([`super::journals::load`]), so a ledger pick ([`ChartPick`]) names one of
//! them by its session and trade. Owner: this crate; the paint that reads the
//! rows is `quantick_session::trade_scene`.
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

/// One market's journaled round trips, oldest close first.
#[derive(Default)]
pub struct JournaledTrades {
    read: Option<Read>,
}

struct Read {
    dir: PathBuf,
    symbol: String,
    rows: Vec<HistoryRow>,
}

impl JournaledTrades {
    /// What the last read found; empty before one.
    #[must_use]
    pub fn rows(&self) -> &[HistoryRow] {
        self.read.as_ref().map_or(&[], |read| read.rows.as_slice())
    }

    /// The journal changed: the next [`Self::follow`] reads again.
    pub fn forget(&mut self) {
        self.read = None;
    }

    /// Read the journals of `env`'s market, leaving out the files this
    /// session still writes (their trades are the session's own). Reads only
    /// when nothing is held for this folder and market; a blank market reads
    /// nothing. Answers whether it read.
    pub fn follow(&mut self, env: &ReportEnv<'_>) -> bool {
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
        self.read = Some(Read {
            dir: dir.to_owned(),
            symbol: symbol.to_owned(),
            rows,
        });
        true
    }
}

#[cfg(test)]
#[path = "chart_trades_tests.rs"]
mod tests;
