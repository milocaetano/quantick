//! What a line of a market-data plugin that quantick cannot read may have cost,
//! and when such lines, or no line at all, end its session.
//!
//! Contract: nothing of a line leaves here but its `type`, its size, its symbol
//! and its request number, and only the first two are ever shown or logged: a
//! line may hold account data.

use quantick_sources::plugin::PluginToHostMsg;
use serde_json::{Value, json};

use crate::exec_session::{PING_INTERVAL, SILENCE_LIMIT_MS, kind_of};

/// Broken lines in a row, none readable between, that end a session: a healthy
/// plugin answers a `ping` well before it breaks this many, and a flood of
/// garbage gets there at once.
pub(crate) const BROKEN_LIMIT: u32 = 100;

/// The silence that ends a market-data session: three times an order
/// session's, because the plugins that ship answer no `ping` while they connect,
/// which takes MetaTrader 5 up to 60 s and Cedro, on two silent hosts, 50 s.
const DATA_SILENCE_MS: i64 = 3 * SILENCE_LIMIT_MS;
/// Pings without a readable line that end a session.
const QUIET_PINGS: u128 = DATA_SILENCE_MS as u128 / PING_INTERVAL.as_millis();

/// What the chart may be missing because of a line.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Lost {
    /// Prints, or a gap the plugin told.
    Tape,
    Book,
    Candles,
    OlderPage,
    /// No `type` to go by, so any of them.
    Anything,
    /// A message that carries none of them.
    Nothing,
    /// A type this version does not know: it could have shown nothing of it.
    Unknown,
}

/// A line that is no message of the protocol.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Unread {
    pub(crate) lost: Lost,
    /// The `type` it names, only when it is a word safe to show.
    pub(crate) kind: Option<String>,
    pub(crate) symbol: Option<String>,
    pub(crate) request_id: Option<u64>,
}

impl Unread {
    /// A line nothing is known of, as one longer than the limit.
    pub(crate) const ANY: Self = Self {
        lost: Lost::Anything,
        kind: None,
        symbol: None,
        request_id: None,
    };

    pub(crate) fn of(line: &[u8]) -> Self {
        let Ok(value) = serde_json::from_slice::<Value>(line) else {
            return Self::ANY;
        };
        let lost = match value.get("type").and_then(Value::as_str) {
            None => Lost::Anything,
            Some(named) if !is_known(named) => Lost::Unknown,
            Some("trade" | "trades_batch" | "recovered_trades" | "tape_backfill" | "tape_gap") => {
                Lost::Tape
            }
            Some("book_snapshot" | "book_delta" | "book_down") => Lost::Book,
            Some("ohlcv_history") => Lost::Candles,
            Some("history_prepended") => Lost::OlderPage,
            Some(_) => Lost::Nothing,
        };
        Self {
            lost,
            kind: kind_of(line),
            symbol: value
                .get("symbol")
                .and_then(Value::as_str)
                .map(str::to_owned),
            request_id: value.get("request_id").and_then(Value::as_u64),
        }
    }
}

/// Whether the protocol has a message of this `type`, asked of the wire type
/// itself so no list of names is kept beside it.
fn is_known(named: &str) -> bool {
    let bare = serde_json::from_value::<PluginToHostMsg>(json!({ "type": named }));
    !bare.is_err_and(|error| error.to_string().starts_with("unknown variant"))
}

/// The count of what a session has said and left unsaid. It keeps no clock: it
/// is told of each line and of each `ping` sent.
#[derive(Debug, Default)]
pub(crate) struct Health {
    quiet_pings: u128,
    broken_in_a_row: u32,
    /// Every line dropped in this session.
    pub(crate) dropped: u64,
}

impl Health {
    pub(crate) fn read(&mut self) {
        self.quiet_pings = 0;
        self.broken_in_a_row = 0;
    }

    /// A line was dropped. A type not known yet is a newer plugin's, so it
    /// counts towards no limit; it is no sign of life either. Returns why the
    /// session ends, when it does.
    pub(crate) fn dropped(&mut self, lost: Lost) -> Option<String> {
        self.dropped = self.dropped.saturating_add(1);
        if lost != Lost::Unknown {
            self.broken_in_a_row += 1;
        }
        (self.broken_in_a_row >= BROKEN_LIMIT)
            .then(|| format!("it sent {BROKEN_LIMIT} lines in a row that quantick cannot read"))
    }

    /// A `ping` is due. Returns why the session ends, when it does.
    pub(crate) fn pinged(&mut self) -> Option<String> {
        self.quiet_pings += 1;
        (self.quiet_pings > QUIET_PINGS).then(|| {
            let secs = DATA_SILENCE_MS / 1_000;
            format!("it said nothing quantick can read for {secs} s")
        })
    }
}

#[cfg(test)]
#[path = "unread_tests.rs"]
mod unread_tests;
