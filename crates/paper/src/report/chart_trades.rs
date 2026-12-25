//! The journaled round trips a chart paints beside its session's: one
//! market's earlier sessions, read back once and again only when told.
//!
//! Contract: [`JournaledTrades::wanted`] answers the read of the account's
//! market at most once per change: when the folder or the market moved, or the
//! host's journal generation, which the host moves on every journal write,
//! edit or import it hears of. The host runs it on any thread and hands the
//! answer to [`JournaledTrades::install`]; the rows held stay until then, but
//! never another market's. The rows are the ledger's own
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
    /// The folder and market the rows are of, once asked for.
    market: Option<(PathBuf, String)>,
    generation: u64,
    found: FoundTrades,
}

/// What a [`MarketRead`] found: earlier sessions' trades, and apart the
/// broker trades of this one.
#[derive(Default)]
pub struct FoundTrades {
    rows: Vec<HistoryRow>,
    session_broker: Vec<HistoryRow>,
}

/// One read of a market's journals, holding all it needs.
pub struct MarketRead {
    dir: PathBuf,
    symbol: String,
    /// The simulator files this session writes: their trades are in memory.
    live: Vec<PathBuf>,
    session_broker: Vec<PathBuf>,
}

impl MarketRead {
    /// Read the journals; a blank market reads nothing.
    #[must_use]
    pub fn run(&self) -> FoundTrades {
        let dir = &self.dir;
        if self.symbol.is_empty() {
            return FoundTrades::default();
        }
        let rows = super::journals::load(dir, Some(&self.symbol), &self.live).rows;
        let keys: Vec<_> = (self.session_broker.iter())
            .filter_map(|path| SessionKey::of(dir, path))
            .collect();
        let (session_broker, rows) = rows
            .into_iter()
            .partition(|row| row.session.as_ref().is_some_and(|key| keys.contains(key)));
        FoundTrades {
            rows,
            session_broker,
        }
    }
}

impl JournaledTrades {
    /// What the last read found of earlier sessions; empty before one.
    #[must_use]
    pub fn rows(&self) -> &[HistoryRow] {
        &self.found.rows
    }

    /// The broker trades this session closed, read from the files it writes.
    #[must_use]
    pub fn session_broker_rows(&self) -> &[HistoryRow] {
        &self.found.session_broker
    }

    /// The read `env`'s market is due, if any. The rows of `session_broker`,
    /// the broker files this session writes, are held apart.
    pub fn wanted(
        &mut self,
        env: &ReportEnv<'_>,
        session_broker: &[PathBuf],
        generation: u64,
    ) -> Option<MarketRead> {
        let changed = std::mem::replace(&mut self.generation, generation) != generation;
        let held = (self.market.as_ref())
            .is_some_and(|(dir, symbol)| dir == env.dir && symbol == env.symbol);
        if held && !changed {
            return None;
        }
        if !held {
            self.found = FoundTrades::default();
            self.market = Some((env.dir.to_owned(), env.symbol.to_owned()));
        }
        Some(MarketRead {
            dir: env.dir.to_owned(),
            symbol: env.symbol.to_owned(),
            live: env.session_journal_paths.to_vec(),
            session_broker: session_broker.to_vec(),
        })
    }

    /// Hold what the last read asked for found.
    pub fn install(&mut self, found: FoundTrades) {
        self.found = found;
    }
}

#[cfg(test)]
#[path = "chart_trades_tests.rs"]
mod tests;
