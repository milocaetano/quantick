//! The execution extension of the plugin protocol: order routing and reports.
//!
//! Every `Decimal` here is a JSON string on the wire. A JSON number is refused,
//! because a reader may round it through a float.

use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};

use crate::ProtocolError;

/// Supported version of the execution extension.
pub const PLUGIN_EXECUTION_VERSION_V1: u32 = 1;

/// The ids of a flatten's closing orders: this, then the `request`.
pub const FLATTEN_ID_PREFIX: &str = "flatten-";

/// The `execution` object of `hello`. Its presence alone turns execution on.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PluginExecution {
    pub version: u32,
    pub venue: String,
    pub stops: StopStyle,
    pub linked_exits: bool,
    pub flatten_cancels: FlattenCancels,
}

impl PluginExecution {
    /// Check that this crate speaks the declared version.
    ///
    /// # Errors
    ///
    /// Returns the version when it is not [`PLUGIN_EXECUTION_VERSION_V1`].
    pub fn validate(&self) -> Result<(), ProtocolError> {
        if self.version == PLUGIN_EXECUTION_VERSION_V1 {
            return Ok(());
        }
        Err(ProtocolError::new(format!(
            "unsupported execution version {} (expected {PLUGIN_EXECUTION_VERSION_V1})",
            self.version
        )))
    }
}

/// The order a triggered stop becomes at the venue.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StopStyle {
    Market,
    Limit,
}

/// The working orders the venue's flatten cancels.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FlattenCancels {
    /// Only orders the core sent.
    Own,
    /// Every order on the symbol, also those the core did not send.
    All,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OrderSide {
    Buy,
    Sell,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OrderKind {
    Market,
    Limit,
    Stop,
}

/// Why an order exists. `Stop` and `Target` appear in reports only: they are
/// the orders of a [`ProtectPlace`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OrderRole {
    Entry,
    Close,
    Stop,
    Target,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OrderStatus {
    Queued,
    Working,
    PartiallyFilled,
    Filled,
    Cancelled,
    Rejected,
    Expired,
    /// The plugin cannot tell: the order may be live at the broker.
    Unknown,
}

impl OrderStatus {
    /// Whether the order can no longer trade. [`OrderStatus::Unknown`] is not final.
    #[must_use]
    pub fn is_final(self) -> bool {
        matches!(
            self,
            Self::Filled | Self::Cancelled | Self::Rejected | Self::Expired
        )
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TradeMode {
    Demo,
    Contest,
    Real,
    Unknown,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MarginMode {
    Netting,
    Exchange,
    Hedging,
    Unknown,
}

/// Whether the plugin takes new entries. Exits are carried out either way.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EntryGate {
    Allowed,
    Blocked,
}

/// Why a request was refused, where the core acts on the cause. The refusal is
/// final: nothing was sent to the broker, or nothing more for a flatten.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RefusalReason {
    /// The plugin is on another account than the one named, or does not know its own.
    AccountMismatch,
    /// A reason this version does not know, so that the refusal is still read.
    #[serde(other)]
    Other,
}

/// The account a message is meant for, as the plugin named it in `exec_account`. Two
/// brokers, or a simulator and the real one, may use the same login.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AccountName {
    pub login: u64,
    pub server: String,
    pub trade_mode: TradeMode,
}

impl AccountName {
    /// # Errors
    ///
    /// Returns an error when the server is blank or has white space around it.
    pub fn validate(&self) -> Result<(), ProtocolError> {
        validate_name("a server", &self.server)
    }
}

/// Fields of `order_place`: create one order.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OrderPlace {
    pub account: AccountName,
    pub id: String,
    pub symbol: String,
    pub side: OrderSide,
    pub kind: OrderKind,
    pub role: OrderRole,
    #[serde(with = "exact")]
    pub quantity: Decimal,
    #[serde(
        default,
        with = "exact::option",
        skip_serializing_if = "Option::is_none"
    )]
    pub price: Option<Decimal>,
    #[serde(
        default,
        with = "exact::option",
        skip_serializing_if = "Option::is_none"
    )]
    pub stop_price: Option<Decimal>,
    #[serde(
        default,
        with = "exact::option",
        skip_serializing_if = "Option::is_none"
    )]
    pub stop_limit: Option<Decimal>,
}

impl OrderPlace {
    /// Check the names, the role, the quantity and that the prices are above zero
    /// and exactly those `kind` needs at a plugin that declared `execution`.
    ///
    /// # Errors
    ///
    /// Returns the first rule of `order_place` this message breaks.
    pub fn validate(&self, execution: &PluginExecution) -> Result<(), ProtocolError> {
        self.account.validate()?;
        validate_symbol(&self.symbol)?;
        validate_order(&self.id, self.quantity)?;
        if !matches!(self.role, OrderRole::Entry | OrderRole::Close) {
            return Err(self.refusal("carries only the role 'entry' or 'close'"));
        }
        let expected = match self.kind {
            OrderKind::Market => (false, false, false),
            OrderKind::Limit => (true, false, false),
            OrderKind::Stop => (false, true, execution.stops == StopStyle::Limit),
        };
        let given = (
            self.price.is_some(),
            self.stop_price.is_some(),
            self.stop_limit.is_some(),
        );
        if given != expected {
            return Err(self.refusal("carries prices that do not fit its kind"));
        }
        validate_prices(&self.id, &[self.price, self.stop_price, self.stop_limit])
    }

    fn refusal(&self, rule: &str) -> ProtocolError {
        ProtocolError::new(format!("order_place '{}' {rule}", self.id))
    }
}

/// Fields of `protect_place`: the one protective set of a symbol.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProtectPlace {
    pub account: AccountName,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stop_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target_id: Option<String>,
    pub symbol: String,
    pub side: OrderSide,
    #[serde(with = "exact")]
    pub quantity: Decimal,
    #[serde(
        default,
        with = "exact::option",
        skip_serializing_if = "Option::is_none"
    )]
    pub stop_price: Option<Decimal>,
    #[serde(
        default,
        with = "exact::option",
        skip_serializing_if = "Option::is_none"
    )]
    pub stop_limit: Option<Decimal>,
    #[serde(
        default,
        with = "exact::option",
        skip_serializing_if = "Option::is_none"
    )]
    pub target_price: Option<Decimal>,
}

impl ProtectPlace {
    /// Check the names, that each id has its prices, above zero, and that the
    /// plugin that declared `execution` can link the two.
    ///
    /// # Errors
    ///
    /// Returns the first rule of `protect_place` this message breaks.
    pub fn validate(&self, execution: &PluginExecution) -> Result<(), ProtocolError> {
        self.account.validate()?;
        validate_symbol(&self.symbol)?;
        for id in [&self.stop_id, &self.target_id].into_iter().flatten() {
            validate_order(id, self.quantity)?;
        }
        let stop = self.stop_id.is_some();
        let target = self.target_id.is_some();
        let stop_limit = stop && execution.stops == StopStyle::Limit;
        let broken = if !stop && !target {
            "carries no id"
        } else if self.stop_price.is_some() != stop || self.stop_limit.is_some() != stop_limit {
            "carries stop prices that do not fit its stop_id"
        } else if self.target_price.is_some() != target {
            "carries a target_price that does not fit its target_id"
        } else if self.stop_id == self.target_id {
            "uses one id for two orders"
        } else if stop && target && !execution.linked_exits {
            "links two orders at a plugin without linked_exits"
        } else {
            if let Some(id) = &self.stop_id {
                validate_prices(id, &[self.stop_price, self.stop_limit])?;
            }
            if let Some(id) = &self.target_id {
                validate_prices(id, &[self.target_price])?;
            }
            return Ok(());
        };
        Err(ProtocolError::new(format!(
            "protect_place on '{}' {broken}",
            self.symbol
        )))
    }
}

pub(crate) fn validate_symbol(symbol: &str) -> Result<(), ProtocolError> {
    validate_name("a symbol", symbol)
}

pub(crate) fn validate_id(id: &str) -> Result<(), ProtocolError> {
    validate_name("an order id", id)
}

fn validate_name(what: &str, name: &str) -> Result<(), ProtocolError> {
    let bare = name.trim();
    if bare.is_empty() {
        return Err(ProtocolError::new(format!("{what} must not be empty")));
    }
    if bare != name {
        return Err(ProtocolError::new(format!(
            "{what} has white space around it: {name:?}"
        )));
    }
    Ok(())
}

pub(crate) fn validate_prices(id: &str, prices: &[Option<Decimal>]) -> Result<(), ProtocolError> {
    if prices.iter().flatten().any(|price| *price <= Decimal::ZERO) {
        return Err(ProtocolError::new(format!(
            "order '{id}' has a price that is not above zero"
        )));
    }
    Ok(())
}

fn validate_order(id: &str, quantity: Decimal) -> Result<(), ProtocolError> {
    validate_id(id)?;
    if id.starts_with(FLATTEN_ID_PREFIX) {
        return Err(ProtocolError::new(format!(
            "order '{id}' has an id kept for the orders of a flatten"
        )));
    }
    if quantity <= Decimal::ZERO {
        return Err(ProtocolError::new(format!(
            "order '{id}' has a quantity that is not above zero"
        )));
    }
    Ok(())
}

/// State of one order: the fields of `order_report`, also nested in
/// `exec_snapshot`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OrderReport {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    /// `false` for an order the plugin did not receive from the core.
    pub own: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub venue_ref: Option<String>,
    pub symbol: String,
    pub side: OrderSide,
    pub kind: OrderKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub role: Option<OrderRole>,
    pub status: OrderStatus,
    #[serde(with = "exact")]
    pub quantity: Decimal,
    /// Cumulative. With [`OrderStatus::Unknown`] it is what the plugin has
    /// seen, not a final amount.
    #[serde(with = "exact")]
    pub filled: Decimal,
    #[serde(
        default,
        with = "exact::option",
        skip_serializing_if = "Option::is_none"
    )]
    pub avg_price: Option<Decimal>,
    /// The limit price: of a limit order, or of a stop that has one.
    #[serde(
        default,
        with = "exact::option",
        skip_serializing_if = "Option::is_none"
    )]
    pub price: Option<Decimal>,
    #[serde(
        default,
        with = "exact::option",
        skip_serializing_if = "Option::is_none"
    )]
    pub stop_price: Option<Decimal>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub triggered: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<RefusalReason>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
}

impl OrderReport {
    /// Check the names, and that an order of the core or of a flatten has its id.
    ///
    /// # Errors
    ///
    /// Returns the first rule of `order_report` this report breaks.
    pub fn validate(&self) -> Result<(), ProtocolError> {
        validate_symbol(&self.symbol)?;
        match &self.id {
            Some(id) => validate_id(id),
            None if self.own || self.role == Some(OrderRole::Close) => {
                Err(ProtocolError::new(format!(
                    "order_report on '{}' is own: true or a close, and has no id",
                    self.symbol
                )))
            }
            None => Ok(()),
        }
    }
}

/// Net position on one symbol: the fields of `position_report`, also nested in
/// `exec_snapshot`. Reading one refuses the forms the protocol does not allow.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "PositionFields")]
pub struct PositionReport {
    pub symbol: String,
    /// Negative when short. `None` is unknown, which needs `inferred`: never turn it
    /// into zero, because a position may be open.
    #[serde(with = "exact::option", skip_serializing_if = "Option::is_none")]
    pub net: Option<Decimal>,
    #[serde(with = "exact::option", skip_serializing_if = "Option::is_none")]
    pub avg_price: Option<Decimal>,
    /// `true` when the plugin derived the position instead of reading it.
    pub inferred: bool,
}

/// [`PositionReport`] as it is read, before its rules are checked.
#[derive(Deserialize)]
struct PositionFields {
    symbol: String,
    #[serde(default, with = "exact::option")]
    net: Option<Decimal>,
    #[serde(default, with = "exact::option")]
    avg_price: Option<Decimal>,
    inferred: bool,
}

impl TryFrom<PositionFields> for PositionReport {
    type Error = ProtocolError;

    fn try_from(read: PositionFields) -> Result<Self, ProtocolError> {
        if read.net.is_none() && (!read.inferred || read.avg_price.is_some()) {
            return Err(ProtocolError::new(format!(
                "the position on '{}' has no net, so it must be inferred and have no avg_price",
                read.symbol
            )));
        }
        Ok(Self {
            symbol: read.symbol,
            net: read.net,
            avg_price: read.avg_price,
            inferred: read.inferred,
        })
    }
}

/// The part of a `quote_reference` an execution session trades by, read exactly.
///
/// [`crate::PluginToHostMsg::QuoteReference`] serves market data too, so it
/// accepts numbers and rounds a string with more digits than a `Decimal` holds.
/// An execution session reads the same line as this type as well, and refuses it
/// when that fails.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct ExecutionQuote {
    pub symbol: String,
    #[serde(default, with = "exact::option")]
    pub last: Option<Decimal>,
}

impl ExecutionQuote {
    /// Check the symbol and that the price is above zero.
    ///
    /// # Errors
    ///
    /// Returns the first of the two rules this quote breaks.
    pub fn validate(&self) -> Result<(), ProtocolError> {
        validate_symbol(&self.symbol)?;
        if self.last.is_some_and(|last| last <= Decimal::ZERO) {
            return Err(ProtocolError::new(format!(
                "the last price of '{}' is not above zero",
                self.symbol
            )));
        }
        Ok(())
    }
}

/// `Decimal` as a JSON string, refusing a number, a digit it cannot hold and
/// every spelling but the plain one: `_`, `+5`, `.5`, `5.` and `005`.
pub(crate) mod exact {
    use rust_decimal::Decimal;
    use serde::{Deserialize, Deserializer, Serializer, de::Error};

    pub fn serialize<S: Serializer>(value: &Decimal, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_str(value)
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Decimal, D::Error> {
        let text = String::deserialize(deserializer)?;
        if !is_plain(&text) {
            return Err(D::Error::custom(format!(
                "decimal '{text}' is not written plainly"
            )));
        }
        Decimal::from_str_exact(&text)
            .map_err(|error| D::Error::custom(format!("decimal '{text}': {error}")))
    }

    /// An optional `-`, digits without a leading zero, and at most one point
    /// with a digit after it.
    fn is_plain(text: &str) -> bool {
        let digits = |part: &str| !part.is_empty() && part.bytes().all(|b| b.is_ascii_digit());
        let unsigned = text.strip_prefix('-').unwrap_or(text);
        let (whole, places) = match unsigned.split_once('.') {
            Some((whole, places)) => (whole, Some(places)),
            None => (unsigned, None),
        };
        digits(whole) && (whole == "0" || !whole.starts_with('0')) && places.is_none_or(digits)
    }

    pub mod option {
        use rust_decimal::Decimal;
        use serde::{Deserialize, Deserializer, Serializer};

        pub fn serialize<S: Serializer>(
            value: &Option<Decimal>,
            serializer: S,
        ) -> Result<S::Ok, S::Error> {
            match value {
                Some(value) => super::serialize(value, serializer),
                None => serializer.serialize_none(),
            }
        }

        pub fn deserialize<'de, D: Deserializer<'de>>(
            deserializer: D,
        ) -> Result<Option<Decimal>, D::Error> {
            #[derive(Deserialize)]
            struct Exact(#[serde(with = "super")] Decimal);
            Ok(Option::<Exact>::deserialize(deserializer)?.map(|exact| exact.0))
        }
    }
}

#[cfg(test)]
#[path = "execution_tests.rs"]
mod execution_tests;
