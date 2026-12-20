//! Risk per trade: how many contracts the entry gets, before it is placed.
//!
//! The trader says what one trade may lose and the stop says where the loss ends;
//! this turns the pair into a quantity, and says plainly when it cannot.
//! [`quantick_trading::size_for_risk`] owns the arithmetic; whether an entry may
//! be placed is the trader's lock, decided here. One wording: [`RiskState::sentence`].

use std::collections::BTreeMap;

use quantick_engine::Side;
use quantick_trading::{
    Bracket, Currency, InstrumentMoney, Money, MoneySource, SizeOutcome, SizeRefusal, size_for_risk,
};
use rust_decimal::Decimal;

/// How the risk per trade is expressed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum RiskBasis {
    /// Off: the trader types the quantity.
    #[default]
    Off,
    /// A fixed amount of money per trade.
    Amount,
    /// A percentage of the declared practice capital in the instrument's
    /// own currency.
    PercentOfCapital,
}

impl RiskBasis {
    /// The token this basis persists and travels as.
    pub fn token(self) -> &'static str {
        match self {
            Self::Off => "off",
            Self::Amount => "amount",
            Self::PercentOfCapital => "percent",
        }
    }

    /// The basis `token` names, or `None`; an unknown token reads as "never set".
    pub fn from_token(token: &str) -> Option<Self> {
        match token.trim().to_ascii_lowercase().as_str() {
            "off" => Some(Self::Off),
            "amount" => Some(Self::Amount),
            "percent" => Some(Self::PercentOfCapital),
            _ => None,
        }
    }
}

/// What the trader set. Persisted in the paper-state sidecar.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RiskSettings {
    pub basis: RiskBasis,
    /// The fixed amount, when the basis is [`RiskBasis::Amount`].
    pub amount: Decimal,
    /// The currency `amount` was entered in.
    ///
    /// Carried, never assumed from the tab's instrument: the settings are app-wide,
    /// and a hundred reais must not become a hundred dollars on a tab switch.
    /// `None` means never set, and adopts the instrument's own currency.
    pub amount_currency: Option<Currency>,
    /// The percentage, when the basis is [`RiskBasis::PercentOfCapital`].
    pub percent: Decimal,
    /// Refuse an entry whose risk exceeds the budget.
    pub lock: bool,
}

impl Default for RiskSettings {
    fn default() -> Self {
        Self {
            basis: RiskBasis::Off,
            amount: Decimal::ZERO,
            amount_currency: None,
            percent: Decimal::ZERO,
            lock: true,
        }
    }
}

/// The risk surface as the ticket draws it: copies of the account's, so the
/// account changes only through its own edits (`apply_risk_draft`).
pub struct RiskDraft {
    pub symbol: String,
    pub settings: RiskSettings,
    pub capital: Capital,
    pub book: InstrumentBook,
    /// The catalog's money for the symbol, shown until the trader declares their own.
    pub seeded: Option<InstrumentMoney>,
}

/// What the trader set, and for which instrument.
pub struct RiskContext<'a> {
    pub settings: &'a RiskSettings,
    pub capital: &'a Capital,
    /// The declared records and the catalog: a declared
    /// record always outranks the shipped one.
    pub book: PnlBook<'a>,
    pub symbol: &'a str,
}

impl<'a> RiskContext<'a> {
    /// The money this symbol is sized in; see [`PnlBook::money`].
    #[must_use]
    pub fn money(&self) -> Option<&'a InstrumentMoney> {
        self.book.money(self.symbol)
    }
}

/// Why no budget could be resolved at all.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BudgetRefusal {
    /// The mode is off; there is nothing to size against.
    NotSet,
    /// The fixed amount is zero or negative.
    AmountNotPositive,
    /// The percentage is zero or negative.
    PercentNotPositive,
    /// A percentage was asked for in a currency with no declared capital.
    /// Never converted: there is no exchange rate in this workspace.
    NoCapital(Currency),
    /// The fixed amount was entered in one currency and this instrument
    /// trades in another; nothing here converts, so it is refused, never
    /// re-stamped, and with the lock on the entry is refused too.
    AmountInAnotherCurrency { budget: Money, instrument: Currency },
}

/// The practice capital, one amount per currency.
///
/// A map, not a number: nothing here converts between currencies, so nothing may
/// add them; keyed by currency code so the instrument's own currency selects one.
pub type Capital = BTreeMap<String, Decimal>;

pub use crate::instruments::InstrumentBook;
use crate::pnl::PnlBook;

/// Where the risk block's point value and step came from, as the line
/// under them reads: a catalog value is never shown as if nobody knew it.
#[must_use]
pub fn money_note(money: Option<&InstrumentMoney>) -> &'static str {
    match money.map(|money| money.source) {
        Some(MoneySource::Config) => {
            "what one point of price is worth per unit held, and the smallest size you can \
             trade - from instruments.toml; type a value to declare your own for this symbol."
        }
        Some(MoneySource::Venue) => {
            "what one point of price is worth per unit held, and the smallest size you can \
             trade - reported by the venue."
        }
        Some(MoneySource::Declared) => {
            "what one point of price is worth per unit held, and the smallest size you can \
             trade - declared by you; saved per symbol."
        }
        None => {
            "what one point of price is worth per unit held, and the smallest size you can \
             trade. No feed reports these; saved per symbol."
        }
    }
}

/// One instrument's money as the sidecar stores it.
///
/// Decimals travel as strings: a TOML float would round a typed point value.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct InstrumentMoneyRecord {
    /// What one point of price is worth, per unit held.
    pub point_value: String,
    /// The smallest tradable increment of quantity.
    pub size_step: String,
    /// The currency the point value is in.
    pub currency: String,
    /// The smallest tradable quantity; absent reads as one step.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub min_size: Option<String>,
    /// A ceiling on quantity, when the trader wants one; absent is no ceiling.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_size: Option<String>,
}

impl InstrumentMoneyRecord {
    /// The money this record declares, or `None` when it declares nothing
    /// usable.
    ///
    /// A record that does not parse is dropped rather than repaired; the symbol
    /// simply has no money, and the ticket says so.
    pub fn to_money(&self, symbol: &str) -> Option<InstrumentMoney> {
        let parse = |field: &str, text: &str| match Decimal::from_str_exact(text.trim()) {
            Ok(value) => Some(value),
            Err(_) => {
                tracing::warn!(
                    target: "quantick::app",
                    schema_version = 1_u8,
                    event_code = "INSTRUMENT_MONEY_UNREADABLE",
                    symbol,
                    field,
                    value = text,
                    action = "symbol_has_no_money",
                    "an instrument money field is not a number"
                );
                None
            }
        };
        let point_value = parse("point_value", &self.point_value)?;
        let size_step = parse("size_step", &self.size_step)?;
        let min_size = match &self.min_size {
            Some(text) => parse("min_size", text)?,
            None => size_step,
        };
        let max_size = match &self.max_size {
            Some(text) => Some(parse("max_size", text)?),
            None => None,
        };
        let currency = Currency::new(&self.currency)?;
        let money = InstrumentMoney {
            point_value,
            size_step,
            min_size,
            max_size,
            currency,
            source: quantick_trading::MoneySource::Declared,
        };
        // The same grid the kernel would refuse: a bad record reads as no money for
        // this symbol rather than as a refusal on every aim.
        let usable = money.point_value > Decimal::ZERO
            && money.size_step > Decimal::ZERO
            && money.min_size > Decimal::ZERO
            && money.max_size.is_none_or(|max| max >= money.min_size);
        usable.then_some(money)
    }
}

/// The settings the sidecar holds, resolved with the defaults a trader who
/// never touched them should get.
///
/// A number that does not parse reads as never set, not as zero.
pub fn settings_from_sidecar(
    basis: Option<&str>,
    amount: Option<&str>,
    amount_currency: Option<&str>,
    percent: Option<&str>,
    lock: Option<bool>,
) -> RiskSettings {
    let decimal = |text: Option<&str>| {
        text.and_then(|text| Decimal::from_str_exact(text.trim()).ok())
            .unwrap_or(Decimal::ZERO)
    };
    RiskSettings {
        basis: basis.and_then(RiskBasis::from_token).unwrap_or_default(),
        amount: decimal(amount),
        amount_currency: amount_currency.and_then(Currency::new),
        percent: decimal(percent),
        // The lock stands until the trader takes it down. A risk per trade
        // that could be exceeded by default would not be one.
        lock: lock.unwrap_or(true),
    }
}

/// The book the ticket sizes against, from what the sidecar holds.
pub fn book_from_records(records: &BTreeMap<String, InstrumentMoneyRecord>) -> InstrumentBook {
    records
        .iter()
        .filter_map(|(symbol, record)| record.to_money(symbol).map(|money| (symbol.clone(), money)))
        .collect()
}

/// What the sidecar should hold for this book. The inverse of
/// [`book_from_records`], so a value survives a save-and-load unchanged.
pub fn records_from_book(book: &InstrumentBook) -> BTreeMap<String, InstrumentMoneyRecord> {
    book.iter()
        .map(|(symbol, money)| {
            (
                symbol.clone(),
                InstrumentMoneyRecord {
                    point_value: exact(money.point_value),
                    size_step: exact(money.size_step),
                    currency: money.currency.code().to_owned(),
                    min_size: Some(exact(money.min_size)),
                    max_size: money.max_size.map(exact),
                },
            )
        })
        .collect()
}

/// What the sidecar should hold for this capital.
pub fn records_from_capital(capital: &Capital) -> BTreeMap<String, String> {
    capital
        .iter()
        .map(|(code, amount)| (code.clone(), exact(*amount)))
        .collect()
}

/// The capital map, from what the sidecar holds. An amount that does not
/// parse, or is not positive, is no capital at all.
pub fn capital_from_records(records: &BTreeMap<String, String>) -> Capital {
    records
        .iter()
        .filter_map(|(code, amount)| {
            let currency = Currency::new(code)?;
            let amount = Decimal::from_str_exact(amount.trim()).ok()?;
            (amount > Decimal::ZERO).then(|| (currency.code().to_owned(), amount))
        })
        .collect()
}

/// The budget one trade may lose, in the instrument's own currency.
///
/// # Errors
///
/// [`BudgetRefusal`] when the mode is off, the numbers are not positive, or
/// a percentage was asked for against a capital that was never declared.
pub fn budget_for(
    settings: &RiskSettings,
    capital: &Capital,
    currency: &Currency,
) -> Result<Money, BudgetRefusal> {
    match settings.basis {
        RiskBasis::Off => Err(BudgetRefusal::NotSet),
        RiskBasis::Amount => {
            if settings.amount <= Decimal::ZERO {
                return Err(BudgetRefusal::AmountNotPositive);
            }
            if let Some(entered) = &settings.amount_currency
                && entered != currency
            {
                return Err(BudgetRefusal::AmountInAnotherCurrency {
                    budget: Money::new(settings.amount, entered.clone()),
                    instrument: currency.clone(),
                });
            }
            Ok(Money::new(settings.amount, currency.clone()))
        }
        RiskBasis::PercentOfCapital => {
            if settings.percent <= Decimal::ZERO {
                return Err(BudgetRefusal::PercentNotPositive);
            }
            let declared = capital
                .get(currency.code())
                .copied()
                .filter(|amount| *amount > Decimal::ZERO)
                .ok_or_else(|| BudgetRefusal::NoCapital(currency.clone()))?;
            let amount = declared
                .saturating_mul(settings.percent)
                .checked_div(Decimal::ONE_HUNDRED)
                .unwrap_or(Decimal::ZERO);
            if amount <= Decimal::ZERO {
                return Err(BudgetRefusal::PercentNotPositive);
            }
            Ok(Money::new(amount, currency.clone()))
        }
    }
}

/// What the ticket knows about the size of the entry it is about to place.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RiskState {
    /// Fixed risk is off; the quantity is the trader's to type.
    Off,
    /// This symbol has no declared money, so nothing can be sized on it.
    NoInstrumentMoney { symbol: String },
    /// The budget itself could not be resolved.
    NoBudget(BudgetRefusal),
    /// The entry could not be sized against its protection.
    Refused(SizeRefusal),
    /// Sized, and inside the budget.
    Sized {
        quantity: Decimal,
        risk: Money,
        outcome: SizeOutcome,
        budget: Money,
    },
    /// The smallest tradable size already loses more than the budget. With
    /// the lock on, this entry does not go out.
    OverBudget {
        quantity: Decimal,
        risk: Money,
        budget: Money,
        /// Whether `quantity` is the smallest the instrument can trade.
        ///
        /// Above the floor, reducing the size is also a move, so the sentence must not
        /// call it "the smallest size".
        at_minimum: bool,
        /// The widest stop that would fit the budget at this size, in
        /// points, when one can be named.
        fits_within_points: Option<Decimal>,
    },
}

impl RiskState {
    /// The stable token this state travels as, for an operator reading the
    /// session rather than the screen.
    pub fn code(&self) -> &'static str {
        match self {
            Self::Off => "off",
            Self::NoInstrumentMoney { .. } => "instrument_unknown",
            Self::NoBudget(_) => "no_budget",
            Self::Refused(_) => "refused",
            Self::Sized { outcome, .. } => match outcome {
                SizeOutcome::Exact => "sized",
                SizeOutcome::RoundedDown => "short_of_budget",
                SizeOutcome::CappedAtMax => "capped_at_max",
                // Unreachable: an over-budget floor is `OverBudget`.
                SizeOutcome::FlooredAboveBudget => "clamped_at_minimum",
            },
            Self::OverBudget { .. } => "clamped_at_minimum",
        }
    }

    /// The quantity the ticket should carry, when this state names one.
    pub fn derived_quantity(&self) -> Option<Decimal> {
        match self {
            Self::Sized { quantity, .. } | Self::OverBudget { quantity, .. } => Some(*quantity),
            _ => None,
        }
    }

    /// Whether an entry in this state is refused, given the trader's lock:
    /// over the budget, or measured against a budget in another currency,
    /// which nothing here converts and the lock must not let by unjudged.
    pub fn blocks_entry(&self, lock: bool) -> bool {
        lock && matches!(
            self,
            Self::OverBudget { .. } | Self::NoBudget(BudgetRefusal::AmountInAnotherCurrency { .. })
        )
    }

    /// The line the trader reads, and the line an operator reads. One
    /// function, so the two can never say different things.
    pub fn sentence(&self) -> String {
        match self {
            Self::Off => String::new(),
            Self::NoInstrumentMoney { symbol } => format!(
                "risk sizing is off for {symbol}: nothing here knows what one point is worth. \
                 Fill in the point value and the size step to turn it on."
            ),
            Self::NoBudget(refusal) => refusal.sentence(),
            Self::Refused(refusal) => refusal.advice().to_owned(),
            Self::Sized {
                quantity,
                risk,
                outcome,
                budget,
            } => match outcome {
                SizeOutcome::Exact => format!(
                    "{} at risk, the whole of your {} risk per trade",
                    money(risk),
                    money(budget)
                ),
                SizeOutcome::CappedAtMax => format!(
                    "{} is this instrument's largest size - {} at risk, inside your {}",
                    number(*quantity),
                    money(risk),
                    money(budget)
                ),
                SizeOutcome::RoundedDown | SizeOutcome::FlooredAboveBudget => format!(
                    "{} is the largest size inside your {} risk per trade - {} at risk",
                    number(*quantity),
                    money(budget),
                    money(risk)
                ),
            },
            Self::OverBudget {
                quantity,
                risk,
                budget,
                at_minimum,
                fits_within_points,
            } => {
                let tighten = match fits_within_points {
                    Some(points) => format!("Tighten the stop to {} pts, or ", number(*points)),
                    None => "Tighten the stop, or ".to_owned(),
                };
                if *at_minimum {
                    format!(
                        "the smallest size is {} and this stop risks {} - over your {} risk \
                         per trade. {tighten}raise the risk.",
                        number(*quantity),
                        money(risk),
                        money(budget)
                    )
                } else {
                    format!(
                        "{} at this stop risks {} - over your {} risk per trade, because the \
                         ladder's rungs round past it. Reduce the size, tighten the stop, or \
                         raise the risk.",
                        number(*quantity),
                        money(risk),
                        money(budget)
                    )
                }
            }
        }
    }
}

impl BudgetRefusal {
    /// A sentence for the trader, saying what to do instead.
    pub fn sentence(&self) -> String {
        match self {
            Self::NotSet => "set a risk per trade to size the entry from your stop".to_owned(),
            Self::AmountNotPositive => "set a risk per trade above zero".to_owned(),
            Self::PercentNotPositive => "set a risk percentage above zero".to_owned(),
            Self::AmountInAnotherCurrency { budget, instrument } => format!(
                "{} - nothing here converts between currencies. Set a risk in {} to size on it.",
                currency_mismatch(budget, instrument),
                instrument.code()
            ),
            Self::NoCapital(currency) => format!(
                "no {} capital declared, so a percentage of it cannot be sized. Declare a {} \
                 capital, or set a fixed amount - nothing here converts between currencies.",
                currency.code(),
                currency.code()
            ),
        }
    }
}

/// The size this entry gets, and why.
pub fn evaluate(
    context: &RiskContext<'_>,
    side: Side,
    entry: Decimal,
    bracket: &Bracket,
) -> RiskState {
    if context.settings.basis == RiskBasis::Off {
        return RiskState::Off;
    }
    let Some(money) = context.money() else {
        return RiskState::NoInstrumentMoney {
            symbol: context.symbol.to_owned(),
        };
    };
    let budget = match budget_for(context.settings, context.capital, &money.currency) {
        Ok(budget) => budget,
        Err(refusal) => return RiskState::NoBudget(refusal),
    };
    let sized = match size_for_risk(side, entry, bracket, &budget, money) {
        Ok(sized) => sized,
        Err(refusal) => return RiskState::Refused(refusal),
    };
    if sized.outcome == SizeOutcome::FlooredAboveBudget {
        return RiskState::OverBudget {
            quantity: sized.quantity,
            risk: sized.risk,
            at_minimum: true,
            fits_within_points: widest_stop_that_fits(&budget, money),
            budget,
        };
    }
    RiskState::Sized {
        quantity: sized.quantity,
        risk: sized.risk,
        outcome: sized.outcome,
        budget,
    }
}

/// The quantity a ladder's geometry is read at.
///
/// Not the trader's: a rung whose share rounds to zero is dropped, so a small probe
/// misreads the stop distance. The share-weighted distance is scale-invariant, so a
/// fixed coarse probe reads it exactly and never depends on what the field holds.
const GEOMETRY_PROBE_QUANTITY: i64 = 10_000;

/// The size an aimed entry gets, and the protection it was sized against.
///
/// Two passes, because the ladder and the size each need the other: the first reads
/// the share-weighted stop distance at a probe, the second re-resolves at the size
/// that bought and restates the risk of the ladder that will really rest.
/// `resolve` answers with the bracket the ticket would carry at a quantity.
pub fn sized_for_aim(
    context: &RiskContext<'_>,
    side: Side,
    entry: Decimal,
    resolve: &dyn Fn(Decimal) -> Bracket,
) -> (RiskState, Bracket) {
    let probe = resolve(Decimal::from(GEOMETRY_PROBE_QUANTITY));
    let state = evaluate(context, side, entry, &probe);
    let Some(quantity) = state.derived_quantity() else {
        return (state, probe);
    };
    let resting = resolve(quantity);
    if resting == probe {
        return (state, resting);
    }
    let Some(risk) = context
        .money()
        .and_then(|money| quantick_trading::risk_at(side, entry, &resting, quantity, money).ok())
    else {
        return (state, resting);
    };
    (with_restated_risk(state, risk), resting)
}

/// Replace a state's risk with the risk of the ladder that will actually
/// rest, keeping the quantity that was sized.
///
/// The quantity is deliberately *not* recomputed: sizing again could pick a new
/// quantity and a new ladder, chasing its own tail. If the honest risk now exceeds
/// the budget the state says so, which is what the lock acts on.
pub fn with_restated_risk(state: RiskState, restated: Money) -> RiskState {
    match state {
        RiskState::Sized {
            quantity,
            outcome,
            budget,
            ..
        } => {
            if restated.amount > budget.amount {
                RiskState::OverBudget {
                    quantity,
                    risk: restated,
                    // Restated risk arrives from a size the budget did buy,
                    // so it is never the floor.
                    at_minimum: false,
                    fits_within_points: None,
                    budget,
                }
            } else {
                RiskState::Sized {
                    quantity,
                    risk: restated,
                    outcome,
                    budget,
                }
            }
        }
        RiskState::OverBudget {
            quantity,
            budget,
            at_minimum,
            fits_within_points,
            ..
        } => RiskState::OverBudget {
            quantity,
            risk: restated,
            budget,
            at_minimum,
            fits_within_points,
        },
        other => other,
    }
}

/// The widest stop, in points, whose loss at the smallest tradable size
/// still fits inside `budget`.
fn widest_stop_that_fits(budget: &Money, money: &InstrumentMoney) -> Option<Decimal> {
    let per_point = money.min_size.saturating_mul(money.point_value);
    if per_point <= Decimal::ZERO {
        return None;
    }
    let points = budget.amount.checked_div(per_point)?;
    if points <= Decimal::ZERO {
        return None;
    }
    Some(points.round_dp(2).normalize())
}

/// A decimal as saved: exact, no trailing zeros, no exponent, so a value
/// survives a save-and-load unchanged.
fn exact(value: Decimal) -> String {
    crate::format::fmt_exact(value)
}

/// A decimal as a trader reads it in a sentence: at most two places.
fn number(value: Decimal) -> String {
    crate::format::fmt_decimal(value)
}

/// The clause every currency-mismatch sentence opens with, naming both.
pub(crate) fn currency_mismatch(budget: &Money, instrument: &Currency) -> String {
    format!(
        "risk budget is {}; this instrument trades in {}",
        money(budget),
        instrument.code()
    )
}

/// An amount with its currency, in the order a trader reads it.
fn money(value: &Money) -> String {
    format!("{} {}", number(value.amount), value.currency.code())
}

/// What a launch hook asked for: a risk per trade, and optionally the money
/// to measure it in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RiskHook {
    pub settings: RiskSettings,
    pub capital: Capital,
    /// The money to give whichever symbol the tab opens on; `None` leaves it
    /// undeclared.
    pub money: Option<InstrumentMoney>,
}

/// Parse `QUANTICK_PAPER_RISK`.
///
/// Grammar, colon-separated:
///
/// - `100` — lose at most 100 per trade, instrument left undeclared.
/// - `100:0.20:1:BRL` — the same, with this symbol's point value, size step
///   and currency, so a derived size is on screen with no clicks.
/// - `2%@10000:0.20:1:BRL` — a percentage of a declared capital instead.
/// - a trailing `:unlocked` takes the lock down, which is the only way a
///   capture reaches "over budget and still placeable".
///
/// The money triple is all-or-nothing and its currency is required: there is no
/// default currency to fall back on.
pub fn parse_hook(spec: &str) -> Option<RiskHook> {
    let mut fields: Vec<&str> = spec.split(':').map(str::trim).collect();
    let mut lock = true;
    if fields
        .last()
        .is_some_and(|last| last.eq_ignore_ascii_case("unlocked"))
    {
        lock = false;
        fields.pop();
    }
    let (risk, money_fields) = fields.split_first()?;
    let mut capital = Capital::new();
    let settings = if let Some((percent, rest)) = risk.split_once('%') {
        let percent = Decimal::from_str_exact(percent.trim()).ok()?;
        let declared = rest.strip_prefix('@')?;
        let declared = Decimal::from_str_exact(declared.trim()).ok()?;
        if percent <= Decimal::ZERO || declared <= Decimal::ZERO {
            return None;
        }
        RiskSettings {
            basis: RiskBasis::PercentOfCapital,
            amount: Decimal::ZERO,
            amount_currency: None,
            percent,
            lock,
        }
    } else {
        let amount = Decimal::from_str_exact(risk).ok()?;
        if amount <= Decimal::ZERO {
            return None;
        }
        RiskSettings {
            basis: RiskBasis::Amount,
            amount,
            amount_currency: None,
            percent: Decimal::ZERO,
            lock,
        }
    };
    let money = match money_fields {
        [] => None,
        [point_value, size_step, currency] => {
            let point_value = Decimal::from_str_exact(point_value).ok()?;
            let size_step = Decimal::from_str_exact(size_step).ok()?;
            let currency = Currency::new(currency)?;
            if point_value <= Decimal::ZERO || size_step <= Decimal::ZERO {
                return None;
            }
            Some(InstrumentMoney {
                point_value,
                size_step,
                min_size: size_step,
                max_size: None,
                currency,
                source: quantick_trading::MoneySource::Declared,
            })
        }
        _ => return None,
    };
    // A percentage needs its capital keyed by the currency it is in, which
    // only the money triple names; without one the request is incomplete.
    if settings.basis == RiskBasis::PercentOfCapital {
        let currency = money.as_ref()?.currency.clone();
        let declared = risk
            .split_once('%')
            .and_then(|(_, rest)| rest.strip_prefix('@'))
            .and_then(|text| Decimal::from_str_exact(text.trim()).ok())?;
        capital.insert(currency.code().to_owned(), declared);
    }
    Some(RiskHook {
        settings,
        capital,
        money,
    })
}

/// A risk hook spec [`parse_hook`] refused. Reported and ignored, never
/// defaulted: a capture run that silently got a different risk than it asked
/// for photographs the wrong thing and says nothing about it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HookRejected {
    /// The spec as given.
    pub value: String,
}

impl HookRejected {
    /// What the hook accepts, for the line that reports the refusal.
    pub const GRAMMAR: &'static str = "QUANTICK_PAPER_RISK wants `<amount>` or \
         `<percent>%@<capital>`, optionally `:<point value>:<size step>:<currency>` \
         and `:unlocked`";
}

#[cfg(test)]
#[path = "risk_sizing_tests.rs"]
mod risk_sizing_tests;
