//! Plain-text CSV trade fixtures that guard determinism, one trade per line:
//! ```text
//! # comment lines and blank lines are ignored
//! agg_id,timestamp_ms,price,quantity,side
//! 1,1700000000000,36000.10,0.005,buy
//! 2,1700000000200,36000.20,0.010,sell
//! ```
//! The header is optional; `side` is the aggressor ([`Side`]). [`write_trades`] inverts [`parse_trades`].

use std::str::FromStr as _;

use rust_decimal::Decimal;

use crate::{Bar, Side, Trade};

/// The canonical trade-fixture header line, written by [`write_trades`] and
/// skipped by [`parse_trades`].
pub const HEADER: &str = "agg_id,timestamp_ms,price,quantity,side";

/// The canonical bar-fixture header line, written by [`write_bars`] and skipped
/// by [`parse_bars`].
pub const BAR_HEADER: &str =
    "open_time,close_time,open,high,low,close,buy_volume,sell_volume,trade_count";

/// An error encountered while parsing a trade fixture.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParseError {
    /// 1-based line number in the source text.
    pub line: usize,
    /// What went wrong.
    pub message: String,
}

impl std::fmt::Display for ParseError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "trade fixture parse error on line {}: {}",
            self.line, self.message
        )
    }
}

impl std::error::Error for ParseError {}

/// Parse trades from CSV text; blank lines, `#` comments and a [`HEADER`] are skipped.
/// # Errors
/// A [`ParseError`] (1-based line) on the first malformed row.
pub fn parse_trades(text: &str) -> Result<Vec<Trade>, ParseError> {
    let mut trades = Vec::new();
    for (idx, raw) in text.lines().enumerate() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') || line == HEADER {
            continue;
        }
        trades.push(parse_trade_line(line, idx + 1)?);
    }
    Ok(trades)
}

fn parse_trade_line(line: &str, line_no: usize) -> Result<Trade, ParseError> {
    let mkerr = |message: String| ParseError {
        line: line_no,
        message,
    };
    let fields: Vec<&str> = line.split(',').map(str::trim).collect();
    if fields.len() != 5 {
        return Err(mkerr(format!(
            "expected 5 comma-separated fields, found {}",
            fields.len()
        )));
    }
    let agg_id = fields[0]
        .parse::<u64>()
        .map_err(|e| mkerr(format!("agg_id `{}`: {e}", fields[0])))?;
    let timestamp_ms = fields[1]
        .parse::<i64>()
        .map_err(|e| mkerr(format!("timestamp_ms `{}`: {e}", fields[1])))?;
    let price =
        Decimal::from_str(fields[2]).map_err(|e| mkerr(format!("price `{}`: {e}", fields[2])))?;
    let quantity = Decimal::from_str(fields[3])
        .map_err(|e| mkerr(format!("quantity `{}`: {e}", fields[3])))?;
    let side = match fields[4] {
        "buy" => Side::Buy,
        "sell" => Side::Sell,
        other => return Err(mkerr(format!("side `{other}` (expected `buy` or `sell`)"))),
    };
    Ok(Trade {
        agg_id,
        timestamp_ms,
        price,
        quantity,
        side,
    })
}

/// Serialise trades to CSV fixture text, with the [`HEADER`] line; inverse of [`parse_trades`].
#[must_use]
pub fn write_trades(trades: &[Trade]) -> String {
    let mut out = String::with_capacity(HEADER.len() + 1 + trades.len() * 40);
    out.push_str(HEADER);
    out.push('\n');
    for t in trades {
        out.push_str(&format!(
            "{},{},{},{},{}\n",
            t.agg_id,
            t.timestamp_ms,
            t.price,
            t.quantity,
            t.side.as_str()
        ));
    }
    out
}

/// Parse expected bars from CSV fixture text (golden output), like [`parse_trades`].
/// # Errors
/// Returns a [`ParseError`] on the first malformed row.
pub fn parse_bars(text: &str) -> Result<Vec<Bar>, ParseError> {
    let mut bars = Vec::new();
    for (idx, raw) in text.lines().enumerate() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') || line == BAR_HEADER {
            continue;
        }
        bars.push(parse_bar_line(line, idx + 1)?);
    }
    Ok(bars)
}

fn parse_bar_line(line: &str, line_no: usize) -> Result<Bar, ParseError> {
    let mkerr = |message: String| ParseError {
        line: line_no,
        message,
    };
    let fields: Vec<&str> = line.split(',').map(str::trim).collect();
    if fields.len() != 9 {
        return Err(mkerr(format!(
            "expected 9 comma-separated fields, found {}",
            fields.len()
        )));
    }
    let int = |value: &str, name: &str| -> Result<i64, ParseError> {
        value
            .parse::<i64>()
            .map_err(|e| mkerr(format!("{name} `{value}`: {e}")))
    };
    let dec = |value: &str, name: &str| -> Result<Decimal, ParseError> {
        Decimal::from_str(value).map_err(|e| mkerr(format!("{name} `{value}`: {e}")))
    };
    Ok(Bar {
        open_time: int(fields[0], "open_time")?,
        close_time: int(fields[1], "close_time")?,
        open: dec(fields[2], "open")?,
        high: dec(fields[3], "high")?,
        low: dec(fields[4], "low")?,
        close: dec(fields[5], "close")?,
        buy_volume: dec(fields[6], "buy_volume")?,
        sell_volume: dec(fields[7], "sell_volume")?,
        trade_count: fields[8]
            .parse::<u64>()
            .map_err(|e| mkerr(format!("trade_count `{}`: {e}", fields[8])))?,
    })
}

/// Serialise bars to CSV fixture text, with the [`BAR_HEADER`] line; inverse of [`parse_bars`].
/// Output is deterministic (fixed field order, canonical `Decimal`), so runs diff byte for byte.
#[must_use]
pub fn write_bars(bars: &[Bar]) -> String {
    let mut out = String::with_capacity(BAR_HEADER.len() + 1 + bars.len() * 80);
    out.push_str(BAR_HEADER);
    out.push('\n');
    for b in bars {
        out.push_str(&format!(
            "{},{},{},{},{},{},{},{},{}\n",
            b.open_time,
            b.close_time,
            b.open,
            b.high,
            b.low,
            b.close,
            b.buy_volume,
            b.sell_volume,
            b.trade_count
        ));
    }
    out
}

#[cfg(test)]
#[path = "fixture_tests.rs"]
mod fixture_tests;
