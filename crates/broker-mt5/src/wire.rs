//! The execution channel's lines, both ways.
//!
//! The contract is the "Execution channel" section of
//! `bridge/mt5/PROTOCOL.md`; `bridge/mt5/quantick_bridge_exec.py` is the
//! other end. Prices and volumes travel as decimal strings in both
//! directions, so nothing on this side ever holds a float.

use quantick_engine::Side;
use rust_decimal::Decimal;
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::{Map, Value, json};

/// The protocol version this crate speaks. A bridge announcing another is
/// never written to. 2: order requests carry `expires_ms`, which a bridge
/// that predates it would ignore. 3: the bridge's own kill switch (`halt`,
/// `resume`, the state's `halted`) and its own exposure on other symbols.
pub const EXEC_SCHEMA_VERSION: u32 = 3;

/// An account as requests, answers and the kill switch name it: a demo and a
/// real account may share login and server.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
pub struct AccountName {
    pub login: u64,
    pub server: String,
    /// `demo`, `contest` or `real`; empty while not read, and from a bridge
    /// that predates it.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub trade_mode: String,
    /// The app holds a halt again and no longer knows its mode: a bridge that
    /// holds it with one keeps to that.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub held: bool,
}

impl AccountName {
    /// Whether both may be one account: a mode either side lacks parts none.
    #[must_use]
    pub fn matches(&self, other: &Self) -> bool {
        self.login == other.login
            && self.server == other.server
            && (self.trade_mode == other.trade_mode
                || self.trade_mode.is_empty()
                || other.trade_mode.is_empty())
    }

    /// The words for it, with its mode where `beside` differs by that alone.
    #[must_use]
    pub fn text(&self, beside: Option<&Self>) -> String {
        let namesake = beside.is_some_and(|b| {
            (b.login, &b.server) == (self.login, &self.server) && !self.matches(b)
        });
        let mode = match self.trade_mode.as_str() {
            "" => String::new(),
            mode if namesake => format!(" ({mode})"),
            _ => String::new(),
        };
        format!("{} at {}{mode}", self.login, self.server)
    }
}

/// One line from the bridge.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Inbound {
    /// First line of every connection.
    ExecHello {
        schema: u32,
        /// Unique per bridge process: the same value after a reconnect means
        /// the bridge still remembers every reply it gave.
        instance: String,
        /// It keeps a halt to the accounts the halt names. An older bridge
        /// sweeps whatever account is logged in.
        #[serde(default)]
        halts_by_account: bool,
    },
    /// The answer to one request.
    Reply(Reply),
    /// The account and everything resting on the watched symbol.
    State(State),
    /// A clean goodbye; the link drops next.
    Bye {
        #[serde(default)]
        reason: String,
    },
}

/// The bridge's answer to one request, the terminal's words verbatim.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Reply {
    /// The request id this answers; `None` for a request that had none.
    pub id: Option<String>,
    /// The terminal's return code; `None` when the bridge refused before
    /// asking the terminal or `order_send` returned nothing: `error` says which.
    pub retcode: Option<i64>,
    #[serde(default)]
    pub comment: Option<String>,
    #[serde(default)]
    pub error: Option<String>,
    /// The order ticket the terminal assigned, 0 when none.
    #[serde(default)]
    pub order: u64,
    #[serde(default)]
    pub deal: u64,
    /// The answer to a `replay_only` resend the bridge never answered
    /// before: it did not execute it, and will not.
    #[serde(default)]
    pub unknown: bool,
    /// The bridge's own refusal code, such as `kill.halted`.
    #[serde(default)]
    pub code: Option<String>,
    /// On an [`ACCOUNT_REFUSED`] code: the account logged in, if it was read.
    #[serde(default)]
    pub logged_in: Option<AccountName>,
    /// On a `halt`: whether the latch reached its file and outlives the
    /// bridge process.
    #[serde(default)]
    pub durable: Option<bool>,
    /// On a `halt` or a `resume`: whether the kill switch is latched after it.
    #[serde(default)]
    pub halted: Option<bool>,
}

/// One pushed snapshot of the watched symbol.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct State {
    pub symbol: String,
    /// The account logged in; login 0, as an older bridge writes it, is none.
    #[serde(default, deserialize_with = "logged_in")]
    pub account: Option<AccountLine>,
    #[serde(default)]
    pub positions: Vec<PositionLine>,
    #[serde(default)]
    pub orders: Vec<OrderLine>,
    /// Deals not yet pushed on this connection, oldest first.
    #[serde(default)]
    pub deals: Vec<DealLine>,
    /// Orders that left the working list, with how they ended.
    #[serde(default)]
    pub closed_orders: Vec<ClosedOrderLine>,
    /// The bridge's kill switch is latched, account-wide.
    #[serde(default)]
    pub halted: bool,
    /// The accounts it is latched for. None: not known, or an older bridge.
    #[serde(default)]
    pub halted_on: Vec<AccountName>,
    /// Own-magic exposure on every symbol but the watched one.
    #[serde(default)]
    pub own_elsewhere: Vec<OwnElsewhereLine>,
    /// The terminal could not list the account: `own_elsewhere` says nothing.
    #[serde(default)]
    pub own_elsewhere_unknown: bool,
    /// An account is logged in, but its positions or orders could not be
    /// listed: `account` is then none.
    #[serde(default)]
    pub lists_unread: bool,
}

fn logged_in<'de, D: Deserializer<'de>>(line: D) -> Result<Option<AccountLine>, D::Error> {
    let line = Option::<AccountLine>::deserialize(line)?;
    Ok(line.filter(|line| line.login != 0))
}

/// A text, empty for anything else: that field is not read, and the state
/// around it still is.
fn text<'de, D: Deserializer<'de>>(value: D) -> Result<String, D::Error> {
    Ok(match Value::deserialize(value)? {
        Value::String(text) => text,
        _ => String::new(),
    })
}

/// A price that may be absent; one that is no text is there and empty.
fn text_or_none<'de, D: Deserializer<'de>>(value: D) -> Result<Option<String>, D::Error> {
    Ok(match Value::deserialize(value)? {
        Value::Null => None,
        Value::String(text) => Some(text),
        _ => Some(String::new()),
    })
}

/// Own exposure on one other symbol: net volume (bought positive), open
/// positions and working orders.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct OwnElsewhereLine {
    pub symbol: String,
    pub net_volume: String,
    pub positions: u32,
    pub orders: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct AccountLine {
    pub login: u64,
    pub server: String,
    pub company: String,
    pub trade_mode: String,
    pub margin_mode: String,
    pub balance: String,
    pub currency: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct PositionLine {
    pub ticket: u64,
    /// What its deals name, when a fill that turned it changed the ticket.
    #[serde(default)]
    pub identifier: Option<u64>,
    #[serde(default, deserialize_with = "text")]
    pub side: String,
    #[serde(default, deserialize_with = "text")]
    pub volume: String,
    #[serde(default, deserialize_with = "text")]
    pub price_open: String,
    #[serde(default, deserialize_with = "text_or_none")]
    pub sl: Option<String>,
    #[serde(default, deserialize_with = "text_or_none")]
    pub tp: Option<String>,
    pub magic: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct OrderLine {
    pub ticket: u64,
    pub side: String,
    pub kind: String,
    pub volume: String,
    pub price: String,
    pub sl: Option<String>,
    pub tp: Option<String>,
    pub magic: u64,
    /// The order's comment, the id of the request that placed it. An older
    /// bridge does not say it.
    #[serde(default)]
    pub comment: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct DealLine {
    pub ticket: u64,
    pub order: u64,
    pub position_id: u64,
    pub side: String,
    pub entry: String,
    pub reason: String,
    pub volume: String,
    pub price: String,
    pub magic: u64,
    /// As on [`OrderLine`].
    #[serde(default)]
    pub comment: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct ClosedOrderLine {
    pub ticket: u64,
    pub state: String,
}

/// Decode one line, or `None` for anything this side does not understand.
#[must_use]
pub fn decode(line: &str) -> Option<Inbound> {
    serde_json::from_str(line).ok()
}

/// A decimal string off the wire.
#[must_use]
pub fn decimal(text: &str) -> Option<Decimal> {
    text.trim().parse().ok()
}

/// A wire side.
#[must_use]
pub fn side(text: &str) -> Option<Side> {
    match text {
        "buy" => Some(Side::Buy),
        "sell" => Some(Side::Sell),
        _ => None,
    }
}

fn side_text(side: Side) -> &'static str {
    match side {
        Side::Buy => "buy",
        Side::Sell => "sell",
    }
}

fn number(value: Decimal) -> Value {
    Value::String(value.normalize().to_string())
}

fn optional(value: Option<Decimal>) -> Value {
    value.map_or(Value::Null, number)
}

/// The reply code of a request the kill switch refused.
pub const KILL_HALTED: &str = "kill.halted";

/// The reply codes of a request made for another account than the one logged
/// in, and of one the bridge could not tell for: nothing of it was sent.
pub const ACCOUNT_REFUSED: [&str; 2] = ["account.other", "account.unread"];

/// What every request carries for the terminal to stamp it with.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Stamp<'a> {
    pub magic: u64,
    pub deviation_points: u32,
    /// Unix milliseconds from which the bridge must not execute the request:
    /// by then quantick may have declared the link lost and stopped waiting
    /// for its answer. Never on a `watch`, a `halt` or a `resume`.
    pub expires_ms: Option<i64>,
    /// The account the request was made for. A bridge sends it to no other,
    /// and to none if this is `None`.
    pub account: Option<&'a AccountName>,
    /// It takes risk off: worth a second look at an account that is not read.
    pub exit: bool,
}

/// One request to the bridge, before its id is attached.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Request {
    Watch {
        symbol: String,
    },
    Submit {
        symbol: String,
        side: Side,
        kind: &'static str,
        volume: Decimal,
        price: Option<Decimal>,
        sl: Option<Decimal>,
        tp: Option<Decimal>,
    },
    Cancel {
        order: u64,
    },
    Modify {
        order: u64,
        price: Decimal,
        sl: Option<Decimal>,
        tp: Option<Decimal>,
    },
    PositionStops {
        symbol: String,
        position: u64,
        sl: Option<Decimal>,
        tp: Option<Decimal>,
    },
    Close {
        position: u64,
        volume: Decimal,
    },
    /// Latch the bridge's kill switch: it flattens own exposure on every
    /// symbol of these accounts and refuses entries until resumed.
    Halt {
        accounts: Vec<AccountName>,
    },
    /// Clear the kill switch.
    Resume,
}

/// `line` asked again after a dropped link, for its remembered answer only:
/// a bridge that never received it answers `unknown` and executes nothing.
#[must_use]
pub fn replay_only(line: &str) -> String {
    match serde_json::from_str::<Value>(line) {
        Ok(Value::Object(mut fields)) => {
            fields.insert("replay_only".into(), Value::Bool(true));
            Value::Object(fields).to_string()
        }
        // Never a line this side wrote; sent as it is, it could execute.
        _ => String::new(),
    }
}

impl Request {
    /// The line for this request, carrying `id`.
    #[must_use]
    pub fn encode(&self, id: &str, stamp: Stamp<'_>) -> String {
        let mut line = Map::new();
        line.insert("id".into(), json!(id));
        let mut put = |key: &str, value: Value| {
            line.insert(key.into(), value);
        };
        match self {
            Self::Watch { symbol } => {
                put("type", json!("watch"));
                put("halts_by_account", json!(true));
                put("symbol", json!(symbol));
            }
            Self::Submit {
                symbol,
                side,
                kind,
                volume,
                price,
                sl,
                tp,
            } => {
                put("type", json!("submit"));
                put("symbol", json!(symbol));
                put("side", json!(side_text(*side)));
                put("kind", json!(kind));
                put("volume", number(*volume));
                if let Some(price) = price {
                    put("price", number(*price));
                }
                put("sl", optional(*sl));
                put("tp", optional(*tp));
                put("magic", json!(stamp.magic));
                put("deviation", json!(stamp.deviation_points));
                put("comment", json!(id));
            }
            Self::Cancel { order } => {
                put("type", json!("cancel"));
                put("order", json!(order));
            }
            Self::Modify {
                order,
                price,
                sl,
                tp,
            } => {
                put("type", json!("modify"));
                put("order", json!(order));
                put("price", number(*price));
                put("sl", optional(*sl));
                put("tp", optional(*tp));
            }
            Self::PositionStops {
                symbol,
                position,
                sl,
                tp,
            } => {
                put("type", json!("sltp"));
                put("symbol", json!(symbol));
                put("position", json!(position));
                put("sl", optional(*sl));
                put("tp", optional(*tp));
                put("magic", json!(stamp.magic));
            }
            Self::Close { position, volume } => {
                put("type", json!("close"));
                put("position", json!(position));
                put("volume", number(*volume));
                put("magic", json!(stamp.magic));
                put("deviation", json!(stamp.deviation_points));
                put("comment", json!(id));
            }
            Self::Halt { accounts } => {
                put("type", json!("halt"));
                put("accounts", json!(accounts));
            }
            Self::Resume => put("type", json!("resume")),
        }
        // A late halt is still wanted, and a resume trades nothing.
        if !matches!(self, Self::Watch { .. } | Self::Halt { .. } | Self::Resume) {
            if let Some(expires_ms) = stamp.expires_ms {
                line.insert("expires_ms".into(), json!(expires_ms));
            }
            line.insert("account".into(), json!(stamp.account));
            if stamp.exit {
                line.insert("exit".into(), json!(true));
            }
        }
        Value::Object(line).to_string()
    }
}

#[cfg(test)]
#[path = "wire_tests.rs"]
mod tests;
