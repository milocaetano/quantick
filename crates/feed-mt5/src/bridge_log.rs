//! What a bridge says about itself on stderr, read as something a person can
//! act on.
//!
//! Both bridges (`plugins/metatrader/bridge/quantick_bridge.py` and the `QuantickBridge.mq5`
//! Expert Advisor) print one JSON object per line, each carrying an
//! `event_code` from a fixed vocabulary — the same vocabulary this crate uses
//! for its own `MT5_*` logs. That was already enough to *diagnose* a broken
//! setup by reading a log file. It was not enough to *tell* someone, in the
//! chart they are staring at, that MetaTrader is closed.
//!
//! This module is the translation: bridge line in, [`BridgeReport`] out, with
//! the one next step spelled out for the codes a normal user can actually hit.
//! It stays here rather than in the app because the vocabulary is the bridge's,
//! and this crate is where the bridge protocol already lives — a second copy of
//! these strings next to the UI would drift the first time a code is renamed.
//!
//! Unrecognized and non-JSON lines report nothing. A bridge is allowed to log
//! whatever it likes (a Python traceback is not JSON); silence here means "keep
//! this in the log", not "swallow it", and the caller still logs the raw line.

use serde_json::Value;

/// The headline every report of an unreachable terminal carries, word for
/// word: the trader reads it on the tab, an operator matches it.
pub const TERMINAL_NOT_RUNNING: &str = "MetaTrader 5 is not running";

/// The one next step that goes with [`TERMINAL_NOT_RUNNING`].
pub const TERMINAL_NOT_RUNNING_NEXT_STEP: &str = "Open the MetaTrader 5 terminal and log in \u{2014} \
     quantick keeps retrying, and fills in what the chart missed once it is back.";

/// The same step once quantick has stopped retrying.
pub const TERMINAL_NOT_RUNNING_GAVE_UP_STEP: &str = "Open the MetaTrader 5 terminal and log in.";

/// The bridge codes that mean the terminal itself cannot be reached: it
/// would not attach at start, or it went away under a running session.
pub const TERMINAL_DOWN_CODES: [&str; 2] =
    ["BRIDGE_TERMINAL_ATTACH_FAILED", "BRIDGE_TERMINAL_LOST"];

/// How much a bridge line matters to the person watching the chart.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BridgeSeverity {
    /// Something is under way and needs nobody: starting, retrying, waiting.
    Progress,
    /// Nothing more will happen until a human does something.
    Attention,
}

/// One bridge line, translated for a reader who is not reading logs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BridgeReport {
    /// The `event_code` this came from, so logs and UI can be correlated.
    pub event_code: String,
    /// Whether this needs the user.
    pub severity: BridgeSeverity,
    /// What happened, in the user's terms — no event codes, no jargon.
    pub headline: String,
    /// The single next step. Always present for [`BridgeSeverity::Attention`];
    /// progress reports have nothing to ask for.
    pub next_step: Option<String>,
    /// Whether the bridge stops after printing this.
    ///
    /// Separate from [`severity`](Self::severity) because the two really do
    /// come apart: a symbol with no Depth of Market needs the user *and* keeps
    /// streaming trades. A caller watching for "did it explain why it died?"
    /// must ask this, not whether something needed attention at some point —
    /// otherwise one survivable warning silences every later crash.
    pub ends_session: bool,
    /// The contract the terminal does not list, as the bridge's own `symbol`
    /// field names it — set only for `BRIDGE_SYMBOL_NOT_FOUND` with a symbol,
    /// so a caller that rolls to the next contract never reads the headline.
    pub unlisted_symbol: Option<String>,
}

impl BridgeReport {
    fn progress(code: &str, headline: impl Into<String>) -> Self {
        Self {
            event_code: code.to_owned(),
            severity: BridgeSeverity::Progress,
            headline: headline.into(),
            next_step: None,
            ends_session: false,
            unlisted_symbol: None,
        }
    }

    /// Needs the user, and the bridge exits after saying it.
    fn fatal(code: &str, headline: impl Into<String>, next_step: impl Into<String>) -> Self {
        Self {
            event_code: code.to_owned(),
            severity: BridgeSeverity::Attention,
            headline: headline.into(),
            next_step: Some(next_step.into()),
            ends_session: true,
            unlisted_symbol: None,
        }
    }

    /// Needs the user, but the bridge carries on with less than the full
    /// picture.
    fn survivable(code: &str, headline: impl Into<String>, next_step: impl Into<String>) -> Self {
        Self {
            event_code: code.to_owned(),
            severity: BridgeSeverity::Attention,
            headline: headline.into(),
            next_step: Some(next_step.into()),
            ends_session: false,
            unlisted_symbol: None,
        }
    }
}

/// The `event_code` of one bridge stderr line, if it has one.
///
/// Useful on its own for callers that log every line but only react to some.
#[must_use]
pub fn event_code_of(line: &str) -> Option<String> {
    let value: Value = serde_json::from_str(line.trim()).ok()?;
    Some(value.get("event_code")?.as_str()?.to_owned())
}

/// Translate one bridge stderr line, or `None` when it says nothing a user
/// needs (unknown code, routine statistics, or not JSON at all).
/// A count with thin spaces every three digits, the way the rest of the UI
/// writes them.
///
/// `1525621` in a sentence the trader is supposed to act on is a number they
/// have to count the digits of. This is the only place the bridge's structured
/// fields become prose, so it is the place that owes them a readable shape.
fn grouped(value: i64) -> String {
    // `unsigned_abs`, not `abs`: this number comes off a bridge's stderr as
    // untrusted JSON, and `i64::MIN.abs()` panics. `report_for_line` exists to
    // survive a garbled line — `noise_reports_nothing_and_never_panics` is the
    // test that says so — and a formatter that can panic on one is a hole in
    // exactly that promise.
    let digits = value.unsigned_abs().to_string();
    let mut out = String::with_capacity(digits.len() + digits.len() / 3 + 1);
    if value < 0 {
        out.push('-');
    }
    for (index, digit) in digits.chars().enumerate() {
        if index > 0 && (digits.len() - index).is_multiple_of(3) {
            out.push('\u{202f}');
        }
        out.push(digit);
    }
    out
}

#[must_use]
pub fn report_for_line(line: &str) -> Option<BridgeReport> {
    let value: Value = serde_json::from_str(line.trim()).ok()?;
    let code = value.get("event_code")?.as_str()?;
    let field = |name: &str| {
        value
            .get(name)
            .and_then(Value::as_str)
            .map(str::to_owned)
            .filter(|text| !text.is_empty())
    };
    let symbol = field("symbol").unwrap_or_else(|| "that contract".to_owned());
    // The backfill's own lines count things, and a count is the whole point of
    // what they say. Grouped for reading: "4000000" in a sentence a trader is
    // meant to act on is a number they have to squint at.
    let count = |name: &str| value.get(name).and_then(Value::as_i64).map(grouped);

    let report = match code {
        // -- fatal, and every one of them has a fix the user can perform ----
        "BRIDGE_NO_MT5_PACKAGE" => BridgeReport::fatal(
            code,
            "The MetaTrader 5 Python package is missing",
            "Install it once, then reconnect: pip install MetaTrader5",
        ),
        "BRIDGE_TERMINAL_ATTACH_FAILED" | "BRIDGE_TERMINAL_LOST" => {
            BridgeReport::fatal(code, TERMINAL_NOT_RUNNING, TERMINAL_NOT_RUNNING_NEXT_STEP)
        }
        "BRIDGE_SYMBOL_NOT_FOUND" => BridgeReport {
            unlisted_symbol: field("symbol"),
            ..BridgeReport::fatal(
                code,
                format!("MetaTrader does not list {symbol}"),
                "Add the contract to Market Watch, or pick the exact name your \
                 broker uses (front-month contracts look like WINQ26).",
            )
        },
        "BRIDGE_SYMBOL_SELECT_FAILED" => BridgeReport::fatal(
            code,
            format!("MetaTrader would not open {symbol}"),
            "Right-click it in Market Watch and choose Show, then reconnect.",
        ),
        "BRIDGE_UTC_OFFSET_UNKNOWN" => BridgeReport::fatal(
            code,
            "The market is quiet, so the server clock could not be measured",
            "Connect once while the market trades — quantick then remembers the \
             offset. Timestamps are never guessed.",
        ),
        // -- under way, nothing to do --------------------------------------
        "BRIDGE_STARTING" => BridgeReport::progress(code, "starting the MetaTrader bridge"),
        "BRIDGE_UTC_OFFSET_MARKET_QUIET" => BridgeReport::progress(
            code,
            "market is quiet — reading the server clock from the last session",
        ),
        "BRIDGE_SESSION_STARTED" => {
            BridgeReport::progress(code, format!("loading {symbol} history from MetaTrader"))
        }
        "BRIDGE_BACKFILL_FAILED" => BridgeReport::progress(
            code,
            "MetaTrader returned no history; the chart starts from live trades",
        ),
        "BRIDGE_DISCONNECTED" => {
            BridgeReport::progress(code, "the bridge lost its connection — reconnecting")
        }
        // -- streaming, but with less than the full picture ------------------
        "BRIDGE_BACKFILL_TRUNCATED" => BridgeReport::survivable(
            code,
            match count("sending") {
                Some(sent) => format!(
                    "{symbol} traded more in this session than quantick opens with — \
                     the newest {sent} prints are on the chart"
                ),
                None => format!("{symbol}'s session was larger than quantick opens with"),
            },
            "The rest of the day is still in MetaTrader: press + older to pull \
             it in. Nothing was lost — this is a limit on what is held at once.",
        ),
        "BRIDGE_BACKFILL_WALK_FAILED" => BridgeReport::survivable(
            code,
            format!("MetaTrader stopped answering partway through {symbol}'s session"),
            "The chart holds what did arrive and keeps streaming. Press + older \
             to ask for the rest.",
        ),
        "BRIDGE_BOOK_SUBSCRIBE_FAILED" => BridgeReport::survivable(
            code,
            format!("{symbol} has no Depth of Market in this terminal"),
            "Trades keep streaming; the book heatmap stays empty. Ask your \
             broker to enable DOM for this contract.",
        ),
        _ => return None,
    };
    Some(report)
}

#[cfg(test)]
#[path = "bridge_log_tests.rs"]
mod bridge_log_tests;
