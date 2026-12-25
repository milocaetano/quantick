//! Pure, deterministic Cedro Socket Crystal PRO line parser and command builder.
//!
//! All parsing is zero-panic and uses saturating arithmetic.

use std::str::FromStr;

use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};

use crate::quote::DataMode;

/// Maximum request ID length accepted by Cedro `GCH` (`E:14` is returned if exceeded).
pub const MAX_REQUEST_ID_LEN: usize = 14;

/// Trade aggressor side normalized for Quantick Provider Plugin Protocol v1.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Aggressor {
    Buy,
    Sell,
    #[default]
    Unknown,
}

impl Aggressor {
    /// Map Cedro `GQT` aggressor flag: `A` -> Buy, `V` -> Sell, anything else -> Unknown.
    pub fn from_cedro(raw: &str) -> Self {
        match raw.trim() {
            "A" | "a" => Self::Buy,
            "V" | "v" => Self::Sell,
            _ => Self::Unknown,
        }
    }
}

/// Book side in Cedro `SAB` messages (`A` = Bid, `V` = Ask).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BookSide {
    Bid,
    Ask,
}

impl BookSide {
    pub fn from_cedro(raw: &str) -> Option<Self> {
        match raw.trim() {
            "A" | "a" => Some(Self::Bid),
            "V" | "v" => Some(Self::Ask),
            _ => None,
        }
    }
}

/// Parsed `V:<sym>:A:...` trade record.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RawTrade {
    pub symbol: String,
    pub time: String,
    pub price: Decimal,
    pub buy_broker: String,
    pub sell_broker: String,
    pub qty: Decimal,
    pub trade_id: String,
    pub condition: String,
    pub aggressor: Aggressor,
    pub original_condition: String,
}

/// Parsed `Z:<sym>:A|U:...` aggregated book level entry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RawBookEntry {
    pub symbol: String,
    pub position: usize,
    pub side: BookSide,
    /// `None` for an order with no limit price (market or opening-price):
    /// it still holds its position in a `BQT` book.
    pub price: Option<Decimal>,
    pub qty: Decimal,
    pub orders: u64,
    pub timestamp: String,
}

/// Parsed `Z:<sym>:D:...` book deletion instruction.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BookDeleteKind {
    /// Type 1: delete single position on one side.
    Single { side: BookSide, position: usize },
    /// Type 2: delete all better-or-equal positions (`0..=position`) on one side.
    BetterOrEqual { side: BookSide, position: usize },
    /// Type 3: clear the entire book (both sides).
    ClearAll,
}

/// Parsed `H:<sym>:<req_id>:...` historical candle record.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RawCandle {
    pub symbol: String,
    pub request_id: String,
    pub close: Decimal,
    pub open: Decimal,
    pub high: Decimal,
    pub low: Decimal,
    pub prev_close: Option<Decimal>,
    pub trades: u64,
    pub volume_qty: Decimal,
    pub volume_fin: Decimal,
    pub timestamp_brt: String,
    pub after_market: bool,
}

/// All parsed inbound messages from Cedro Socket Crystal PRO.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CedroMessage {
    Empty,
    Connected,
    TradeAdd(RawTrade),
    TradeSnapshotEnd {
        symbol: String,
    },
    TradeCancel {
        symbol: String,
        trade_id: String,
        raw: String,
    },
    TradeReset {
        symbol: String,
    },
    BookAdd(RawBookEntry),
    BookUpdate(RawBookEntry),
    BookMove {
        old_position: usize,
        entry: RawBookEntry,
    },
    BookDelete {
        symbol: String,
        kind: BookDeleteKind,
    },
    BookSnapshotEnd {
        symbol: String,
    },
    /// A `B:` add, move or delete that could not be read: every later
    /// position on the book is unreliable until a fresh snapshot.
    BookUnreadable {
        symbol: String,
        raw: String,
    },
    Candle(RawCandle),
    CandleEnd {
        symbol: String,
        request_id: String,
    },
    Quote {
        symbol: String,
        time: String,
        fields: Vec<(u16, String)>,
    },
    ServerTime {
        raw: String,
    },
    Warning {
        severity: Option<u32>,
        message: String,
    },
    Permission {
        raw: String,
        mode: DataMode,
    },
    /// `E:12:<host>` server redirect.
    Redirect {
        host: String,
    },
    /// `E:6`, `E:7`, `E:8`, `E:9` — must stop auto-reconnecting immediately to prevent lockout.
    AuthLockoutError {
        code: u32,
        detail: String,
    },
    /// Any other `E:<code>[:<detail>]` error.
    Error {
        code: u32,
        detail: String,
    },
    Unknown(String),
}

/// Sanitize a symbol or protocol token to prevent CR/LF injection.
pub fn sanitize_symbol(symbol: &str) -> String {
    symbol
        .trim()
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_' | '^'))
        .map(|c| c.to_ascii_uppercase())
        .collect()
}

/// Sanitize and cap a `GCH` request ID to `MAX_REQUEST_ID_LEN` (14) ASCII characters (`E:14`).
pub fn sanitize_request_id(raw: &str) -> String {
    let cleaned: String = raw
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-'))
        .take(MAX_REQUEST_ID_LEN)
        .collect();
    if cleaned.is_empty() {
        "req0".to_string()
    } else {
        cleaned
    }
}

/// Map a Quantick `interval_ms` duration into a Cedro `GCH` period code.
pub fn map_interval_ms_to_candle_period(interval_ms: i64) -> Option<&'static str> {
    match interval_ms {
        60_000 => Some("1"),
        180_000 => Some("3"),
        300_000 => Some("5"),
        900_000 => Some("15"),
        1_800_000 => Some("30"),
        86_400_000 => Some("D"),
        604_800_000 => Some("1W"),
        2_592_000_000 => Some("1M"),
        31_536_000_000 => Some("1Y"),
        _ => None,
    }
}

/// Map a Quantick or Cedro candle interval string into a Cedro `GCH` period code.
pub fn map_candle_period(interval: &str) -> Option<&'static str> {
    match interval.trim() {
        "1" | "1m" => Some("1"),
        "3" | "3m" => Some("3"),
        "5" | "5m" => Some("5"),
        "15" | "15m" => Some("15"),
        "30" | "30m" => Some("30"),
        "D" | "d" | "1d" | "1D" => Some("D"),
        "1W" | "1w" | "W" | "w" => Some("1W"),
        "1M" | "M" => Some("1M"),
        "1Y" | "1y" | "Y" | "y" => Some("1Y"),
        _ => None,
    }
}

pub fn cmd_subscribe_trades(symbol: &str) -> String {
    format!("GQT {} S\r\n", sanitize_symbol(symbol))
}

pub fn cmd_unsubscribe_trades(symbol: &str) -> String {
    format!("UQT {}\r\n", sanitize_symbol(symbol))
}

pub fn cmd_subscribe_book(symbol: &str) -> String {
    format!("BQT {}\r\n", sanitize_symbol(symbol))
}

pub fn cmd_unsubscribe_book(symbol: &str) -> String {
    format!("UBQ {}\r\n", sanitize_symbol(symbol))
}

pub fn cmd_subscribe_quote(symbol: &str) -> String {
    format!("SQT {}\r\n", sanitize_symbol(symbol))
}

pub fn cmd_unsubscribe_quote(symbol: &str) -> String {
    format!("USQ {}\r\n", sanitize_symbol(symbol))
}

pub fn cmd_fetch_candles(symbol: &str, request_id: &str, period: &str, count: u32) -> String {
    let sym = sanitize_symbol(symbol);
    let req_id = sanitize_request_id(request_id);
    let capped_count = count.clamp(1, 5_000);
    format!("GCH {sym} N {req_id} {period} {capped_count}\r\n")
}

pub fn cmd_subscribe_warnings() -> &'static str {
    "SWM\r\n"
}

pub fn cmd_get_time() -> &'static str {
    "GTC\r\n"
}

pub fn cmd_get_permissions() -> &'static str {
    "GUP PM\r\n"
}

pub fn cmd_quit() -> &'static str {
    "QUIT\r\n"
}

/// Parse a single plain-text line received from Cedro Socket Crystal PRO.
pub fn parse_line(raw_line: &str) -> CedroMessage {
    let line = raw_line.trim_matches(|c| c == '\r' || c == '\n').trim();
    if line.is_empty() {
        return CedroMessage::Empty;
    }

    if line.eq_ignore_ascii_case("You are connected")
        || line.to_ascii_lowercase().contains("you are connected")
    {
        return CedroMessage::Connected;
    }

    if let Some(rest) = line.strip_prefix("V:") {
        return parse_trade_line(rest, line);
    }
    if let Some(rest) = line.strip_prefix("B:") {
        return parse_full_book_line(rest, line);
    }
    if let Some(rest) = line.strip_prefix("Z:") {
        return parse_book_line(rest, line);
    }
    if let Some(rest) = line.strip_prefix("H:") {
        return parse_candle_line(rest, line);
    }
    if let Some(rest) = line.strip_prefix("T:") {
        return parse_quote_line(rest, line);
    }
    if let Some(rest) = line.strip_prefix("E:") {
        return parse_error_line(rest, line);
    }
    if let Some(rest) = line.strip_prefix("GTC:") {
        return CedroMessage::ServerTime {
            raw: rest.trim().to_string(),
        };
    }
    if let Some(rest) = line.strip_prefix("SWM:") {
        return parse_warning_line(rest);
    }
    if let Some(rest) = line.strip_prefix("W:") {
        return parse_warning_line(rest);
    }
    if let Some(rest) = line.strip_prefix("GUP:") {
        return parse_permission_line(rest);
    }
    if let Some(rest) = line.strip_prefix("PM:") {
        return parse_permission_line(rest);
    }

    CedroMessage::Unknown(line.to_string())
}

fn parse_trade_line(rest: &str, full: &str) -> CedroMessage {
    let parts: Vec<&str> = rest.split(':').collect();
    if parts.len() < 2 {
        return CedroMessage::Unknown(full.to_string());
    }
    let symbol = parts[0].trim().to_ascii_uppercase();
    let op = parts[1].trim();

    match op {
        "E" => CedroMessage::TradeSnapshotEnd { symbol },
        "R" => CedroMessage::TradeReset { symbol },
        "D" => {
            let trade_id = parts.get(2).copied().unwrap_or("").trim().to_string();
            CedroMessage::TradeCancel {
                symbol,
                trade_id,
                raw: full.to_string(),
            }
        }
        "A" => {
            // V:<sym>:A:<time>:<price>:<buy_broker>:<sell_broker>:<qty>:<trade_id>:<cond>:<aggressor>[:<orig_cond>]
            if parts.len() < 10 {
                return CedroMessage::Unknown(full.to_string());
            }
            let Some(price) = parse_decimal(parts[3]) else {
                return CedroMessage::Unknown(full.to_string());
            };
            let Some(qty) = parse_decimal(parts[6]) else {
                return CedroMessage::Unknown(full.to_string());
            };
            let aggressor = parts
                .get(9)
                .map(|s| Aggressor::from_cedro(s))
                .unwrap_or(Aggressor::Unknown);
            let original_condition = parts.get(10).copied().unwrap_or("").trim().to_string();

            CedroMessage::TradeAdd(RawTrade {
                symbol,
                time: parts[2].trim().to_string(),
                price,
                buy_broker: parts[4].trim().to_string(),
                sell_broker: parts[5].trim().to_string(),
                qty,
                trade_id: parts[7].trim().to_string(),
                condition: parts[8].trim().to_string(),
                aggressor,
                original_condition,
            })
        }
        _ => CedroMessage::Unknown(full.to_string()),
    }
}

/// `B:<sym>:A:<pos>:<dir>:<price>:<qty>:<broker>:...` is one order; `U` carries
/// `<new pos>:<old pos>` before the direction. `D` and `E` match the `Z:` book.
///
/// Every order line counts for the positions after it, so one is never
/// dropped: an order without a limit price keeps its slot unpriced, and a line
/// whose position or side cannot be read is reported as unreadable.
fn parse_full_book_line(rest: &str, full: &str) -> CedroMessage {
    let parts: Vec<&str> = rest.split(':').collect();
    let symbol = parts.first().map(|s| s.trim().to_ascii_uppercase());
    let unreadable = || CedroMessage::BookUnreadable {
        symbol: symbol.clone().unwrap_or_default(),
        raw: full.to_string(),
    };
    let op = parts.get(1).map(|op| op.trim()).unwrap_or("");
    let shift = match op {
        "A" => 0,
        "U" => 1,
        "D" => {
            return match parse_book_line(rest, full) {
                CedroMessage::Unknown(_) => unreadable(),
                message => message,
            };
        }
        _ => return parse_book_line(rest, full),
    };
    let field = |i: usize| parts.get(i).copied().unwrap_or("").trim();
    let (Ok(position), Some(side)) = (
        field(2).parse::<usize>(),
        BookSide::from_cedro(field(3 + shift)),
    ) else {
        return unreadable();
    };
    let entry = RawBookEntry {
        symbol: field(0).to_ascii_uppercase(),
        position,
        side,
        price: parse_decimal(field(4 + shift)).filter(|price| *price > Decimal::ZERO),
        qty: parse_decimal(field(5 + shift)).unwrap_or(Decimal::ZERO),
        orders: 1,
        timestamp: field(7 + shift).to_string(),
    };
    if shift == 0 {
        return CedroMessage::BookAdd(entry);
    }
    match field(3).parse::<usize>() {
        Ok(old_position) => CedroMessage::BookMove {
            old_position,
            entry,
        },
        Err(_) => unreadable(),
    }
}

fn parse_book_line(rest: &str, full: &str) -> CedroMessage {
    let parts: Vec<&str> = rest.split(':').collect();
    if parts.len() < 2 {
        return CedroMessage::Unknown(full.to_string());
    }
    let symbol = parts[0].trim().to_ascii_uppercase();
    let op = parts[1].trim();

    match op {
        "E" => CedroMessage::BookSnapshotEnd { symbol },
        "A" | "U" => {
            // Z:<sym>:A|U:<pos>:<dir A/V>:<price>:<qty>:<orders>[:<ddmmhhmm>]
            if parts.len() < 7 {
                return CedroMessage::Unknown(full.to_string());
            }
            let Ok(position) = parts[2].trim().parse::<usize>() else {
                return CedroMessage::Unknown(full.to_string());
            };
            let Some(side) = BookSide::from_cedro(parts[3]) else {
                return CedroMessage::Unknown(full.to_string());
            };
            let Some(price) = parse_decimal(parts[4]) else {
                return CedroMessage::Unknown(full.to_string());
            };
            let Some(qty) = parse_decimal(parts[5]) else {
                return CedroMessage::Unknown(full.to_string());
            };
            let orders = parts[6].trim().parse::<u64>().unwrap_or(0);
            let timestamp = parts.get(7).copied().unwrap_or("").trim().to_string();

            let entry = RawBookEntry {
                symbol,
                position,
                side,
                price: Some(price),
                qty,
                orders,
                timestamp,
            };
            if op == "A" {
                CedroMessage::BookAdd(entry)
            } else {
                CedroMessage::BookUpdate(entry)
            }
        }
        "D" => {
            // Z:<sym>:D:<type 1|2|3>[:<dir>[:<pos>]]
            if parts.len() < 3 {
                return CedroMessage::Unknown(full.to_string());
            }
            match parts[2].trim() {
                "3" => CedroMessage::BookDelete {
                    symbol,
                    kind: BookDeleteKind::ClearAll,
                },
                "1" | "2" => {
                    if parts.len() < 5 {
                        return CedroMessage::Unknown(full.to_string());
                    }
                    let Some(side) = BookSide::from_cedro(parts[3]) else {
                        return CedroMessage::Unknown(full.to_string());
                    };
                    let Ok(position) = parts[4].trim().parse::<usize>() else {
                        return CedroMessage::Unknown(full.to_string());
                    };
                    let kind = if parts[2].trim() == "1" {
                        BookDeleteKind::Single { side, position }
                    } else {
                        BookDeleteKind::BetterOrEqual { side, position }
                    };
                    CedroMessage::BookDelete { symbol, kind }
                }
                _ => CedroMessage::Unknown(full.to_string()),
            }
        }
        _ => CedroMessage::Unknown(full.to_string()),
    }
}

fn parse_candle_line(rest: &str, full: &str) -> CedroMessage {
    let parts: Vec<&str> = rest.split(':').collect();
    if parts.len() < 3 {
        return CedroMessage::Unknown(full.to_string());
    }
    let symbol = parts[0].trim().to_ascii_uppercase();
    let request_id = parts[1].trim().to_string();

    if parts[2].trim() == "E" {
        return CedroMessage::CandleEnd { symbol, request_id };
    }

    // H:<sym>:<req_id>:<close>:<open>:<high>:<low>:<prev>:<trades>:<vol_qty>:<vol_fin>:<YYYYMMDDHHMM>[:<after_market>]
    if parts.len() < 11 {
        return CedroMessage::Unknown(full.to_string());
    }
    let Some(close) = parse_decimal(parts[2]) else {
        return CedroMessage::Unknown(full.to_string());
    };
    let Some(open) = parse_decimal(parts[3]) else {
        return CedroMessage::Unknown(full.to_string());
    };
    let Some(high) = parse_decimal(parts[4]) else {
        return CedroMessage::Unknown(full.to_string());
    };
    let Some(low) = parse_decimal(parts[5]) else {
        return CedroMessage::Unknown(full.to_string());
    };
    let prev_close = parse_decimal(parts[6]);
    let trades = parts[7].trim().parse::<u64>().unwrap_or(0);
    let volume_qty = parse_decimal(parts[8]).unwrap_or(Decimal::ZERO);
    let volume_fin = parse_decimal(parts[9]).unwrap_or(Decimal::ZERO);
    let timestamp_brt = parts[10].trim().to_string();
    let after_market = parts
        .get(11)
        .map(|v| matches!(v.trim(), "1" | "S" | "s" | "true" | "TRUE"))
        .unwrap_or(false);

    CedroMessage::Candle(RawCandle {
        symbol,
        request_id,
        close,
        open,
        high,
        low,
        prev_close,
        trades,
        volume_qty,
        volume_fin,
        timestamp_brt,
        after_market,
    })
}

fn parse_quote_line(rest: &str, full: &str) -> CedroMessage {
    let trimmed = rest.trim_end_matches('!');
    let mut parts = trimmed.split(':');
    let Some(sym_raw) = parts.next() else {
        return CedroMessage::Unknown(full.to_string());
    };
    let Some(time_raw) = parts.next() else {
        return CedroMessage::Unknown(full.to_string());
    };

    let symbol = sym_raw.trim().to_ascii_uppercase();
    let time = time_raw.trim().to_string();
    let mut fields = Vec::new();

    while let Some(idx_str) = parts.next() {
        if idx_str.is_empty() {
            continue;
        }
        let Some(val_str) = parts.next() else {
            break;
        };
        if let Ok(idx) = idx_str.trim().parse::<u16>() {
            fields.push((idx, val_str.trim().to_string()));
        }
    }

    CedroMessage::Quote {
        symbol,
        time,
        fields,
    }
}

fn parse_error_line(rest: &str, full: &str) -> CedroMessage {
    let mut parts = rest.splitn(2, ':');
    let Some(code_str) = parts.next() else {
        return CedroMessage::Unknown(full.to_string());
    };
    let Ok(code) = code_str.trim().parse::<u32>() else {
        return CedroMessage::Unknown(full.to_string());
    };
    let detail = parts.next().unwrap_or("").trim().to_string();

    match code {
        12 if !detail.is_empty() => CedroMessage::Redirect { host: detail },
        6..=9 => CedroMessage::AuthLockoutError { code, detail },
        _ => CedroMessage::Error { code, detail },
    }
}

fn parse_warning_line(rest: &str) -> CedroMessage {
    let parts: Vec<&str> = rest.splitn(2, ':').collect();
    if parts.len() == 2
        && let Ok(sev) = parts[0].trim().parse::<u32>()
    {
        return CedroMessage::Warning {
            severity: Some(sev),
            message: parts[1].trim().to_string(),
        };
    }
    CedroMessage::Warning {
        severity: None,
        message: rest.trim().to_string(),
    }
}

fn parse_permission_line(rest: &str) -> CedroMessage {
    let raw = rest.trim().to_string();
    let tokens: Vec<&str> = rest.split([':', ';', ',', ' ']).collect();
    let mut mode = DataMode::Unknown;
    for tok in tokens {
        let parsed = DataMode::from_cedro_flag(tok);
        if parsed != DataMode::Unknown {
            // If any market permission is Delay, prefer surfacing Delay over Realtime unless
            // only Realtime is present.
            if parsed == DataMode::Delay {
                mode = DataMode::Delay;
                break;
            }
            mode = parsed;
        }
    }
    CedroMessage::Permission { raw, mode }
}

fn parse_decimal(s: &str) -> Option<Decimal> {
    let trimmed = s.trim();
    if trimmed.is_empty() {
        return None;
    }
    // Accept either dot or comma decimal separators defensively.
    if trimmed.contains(',') && !trimmed.contains('.') {
        let normalized = trimmed.replace(',', ".");
        Decimal::from_str(&normalized).ok()
    } else {
        Decimal::from_str(trimmed).ok()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_gqt_trade_add_end_cancel_and_reset() {
        let msg = parse_line("V:WINFUT:A:090001250:131850:120:45:5:100042:0:A:0\r\n");
        match msg {
            CedroMessage::TradeAdd(t) => {
                assert_eq!(t.symbol, "WINFUT");
                assert_eq!(t.time, "090001250");
                assert_eq!(t.price, Decimal::from(131850));
                assert_eq!(t.buy_broker, "120");
                assert_eq!(t.sell_broker, "45");
                assert_eq!(t.qty, Decimal::from(5));
                assert_eq!(t.trade_id, "100042");
                assert_eq!(t.aggressor, Aggressor::Buy);
            }
            other => panic!("expected TradeAdd, got {other:?}"),
        }

        let sell_msg = parse_line("V:WDOFUT:A:090002:5120.5:3:85:10:100043:0:V:0");
        match sell_msg {
            CedroMessage::TradeAdd(t) => assert_eq!(t.aggressor, Aggressor::Sell),
            other => panic!("expected TradeAdd, got {other:?}"),
        }

        let unknown_agg = parse_line("V:PETR4:A:100000:38.45:3:85:100:100044:0:I:0");
        match unknown_agg {
            CedroMessage::TradeAdd(t) => assert_eq!(t.aggressor, Aggressor::Unknown),
            other => panic!("expected TradeAdd, got {other:?}"),
        }

        assert_eq!(
            parse_line("V:WINFUT:E"),
            CedroMessage::TradeSnapshotEnd {
                symbol: "WINFUT".into()
            }
        );
        assert_eq!(
            parse_line("V:WINFUT:R"),
            CedroMessage::TradeReset {
                symbol: "WINFUT".into()
            }
        );
        assert!(matches!(
            parse_line("V:WINFUT:D:100042"),
            CedroMessage::TradeCancel { trade_id, .. } if trade_id == "100042"
        ));
    }

    #[test]
    fn parses_sab_book_messages() {
        assert!(matches!(
            parse_line("Z:WINFUT:A:0:A:131845:25:4:15040900"),
            CedroMessage::BookAdd(e) if e.position == 0 && e.side == BookSide::Bid && e.qty == Decimal::from(25)
        ));
        assert!(matches!(
            parse_line("Z:WINFUT:U:1:V:131855:40:7:15040901"),
            CedroMessage::BookUpdate(e) if e.position == 1 && e.side == BookSide::Ask && e.orders == 7
        ));
        assert_eq!(
            parse_line("Z:WINFUT:D:1:A:0"),
            CedroMessage::BookDelete {
                symbol: "WINFUT".into(),
                kind: BookDeleteKind::Single {
                    side: BookSide::Bid,
                    position: 0
                }
            }
        );
        assert_eq!(
            parse_line("Z:WINFUT:D:2:V:3"),
            CedroMessage::BookDelete {
                symbol: "WINFUT".into(),
                kind: BookDeleteKind::BetterOrEqual {
                    side: BookSide::Ask,
                    position: 3
                }
            }
        );
        assert_eq!(
            parse_line("Z:WINFUT:D:3"),
            CedroMessage::BookDelete {
                symbol: "WINFUT".into(),
                kind: BookDeleteKind::ClearAll
            }
        );
        assert_eq!(
            parse_line("Z:WINFUT:E"),
            CedroMessage::BookSnapshotEnd {
                symbol: "WINFUT".into()
            }
        );
    }

    #[test]
    fn an_unpriced_order_still_holds_its_position() {
        // A market or opening-price order queues ahead of every limit and may
        // carry no limit price; dropping its line shifts every later position.
        assert!(matches!(
            parse_line("B:WINZ26:A:0:V::5:3:11041005:123:M"),
            CedroMessage::BookAdd(e) if e.position == 0 && e.side == BookSide::Ask
                && e.price.is_none() && e.qty == Decimal::from(5)
        ));
        assert!(matches!(
            parse_line("B:WINZ26:U:0:2:A:0:7:3:11041005:124:O"),
            CedroMessage::BookMove { old_position: 2, entry }
                if entry.position == 0 && entry.price.is_none()
        ));
        assert!(matches!(
            parse_line("B:WINZ26:A:3:A:165870:2:3:11041005:125:L"),
            CedroMessage::BookAdd(e) if e.price == Some(Decimal::from(165870))
        ));
    }

    #[test]
    fn an_unreadable_book_line_is_reported_not_dropped() {
        for line in [
            "B:WINZ26:A:x:V:165870:1:3:11041005",
            "B:WINZ26:U:1:?:A:165870:1:3:11041005",
            "B:WINZ26:D:1:V",
        ] {
            assert_eq!(
                parse_line(line),
                CedroMessage::BookUnreadable {
                    symbol: "WINZ26".into(),
                    raw: line.into()
                },
                "{line}"
            );
        }
    }

    #[test]
    fn winz26_book_uses_the_full_order_book() {
        // `SAB` stops at 15 price levels a side; `BQT` carries every order.
        assert_eq!(cmd_subscribe_book("WINZ26"), "BQT WINZ26\r\n");
        assert_eq!(cmd_unsubscribe_book("WINZ26"), "UBQ WINZ26\r\n");
    }

    #[test]
    fn parses_gch_candles_and_enforces_request_id_limit() {
        let id = sanitize_request_id("very-long-request-identifier-123456");
        assert_eq!(id.len(), MAX_REQUEST_ID_LEN);
        assert_eq!(id, "very-long-requ");

        let msg = parse_line(
            "H:WINFUT:req1:131900:131800:131950:131780:131500:420:1500:197850000:202604150905:0",
        );
        match msg {
            CedroMessage::Candle(c) => {
                assert_eq!(c.symbol, "WINFUT");
                assert_eq!(c.request_id, "req1");
                assert_eq!(c.open, Decimal::from(131800));
                assert_eq!(c.high, Decimal::from(131950));
                assert_eq!(c.low, Decimal::from(131780));
                assert_eq!(c.close, Decimal::from(131900));
                assert_eq!(c.volume_qty, Decimal::from(1500));
                assert_eq!(c.timestamp_brt, "202604150905");
                assert!(!c.after_market);
            }
            other => panic!("expected Candle, got {other:?}"),
        }

        assert_eq!(
            parse_line("H:WINFUT:req1:E"),
            CedroMessage::CandleEnd {
                symbol: "WINFUT".into(),
                request_id: "req1".into(),
            }
        );
    }

    #[test]
    fn parses_sqt_quotes_and_error_codes() {
        let msg = parse_line("T:WINFUT:090005:1:20260415:13:131500:14:131800:110:5:96:RT!");
        match msg {
            CedroMessage::Quote {
                symbol,
                time,
                fields,
            } => {
                assert_eq!(symbol, "WINFUT");
                assert_eq!(time, "090005");
                assert_eq!(fields.len(), 5);
                assert_eq!(fields[0], (1, "20260415".into()));
                assert_eq!(fields[4], (96, "RT".into()));
            }
            other => panic!("expected Quote, got {other:?}"),
        }

        assert_eq!(
            parse_line("E:12:cd102.cedrotech.com"),
            CedroMessage::Redirect {
                host: "cd102.cedrotech.com".into()
            }
        );
        assert_eq!(
            parse_line("E:6:User already logged in"),
            CedroMessage::AuthLockoutError {
                code: 6,
                detail: "User already logged in".into()
            }
        );
        assert_eq!(
            parse_line("E:8:Duplicate login on another server"),
            CedroMessage::AuthLockoutError {
                code: 8,
                detail: "Duplicate login on another server".into()
            }
        );
    }
}
