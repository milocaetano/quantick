//! What an armed script does when its signal fires: ring, or place a paper
//! order of a set size with fixed protective distances.
//!
//! The script answers only *when* — it returns a signal and never an order
//! (the dialect refuses `strategy.*`). Size and protection are the trader's
//! settings on the armed instance, carried here, and the kernel turns them
//! into [`crate::StrategyParams`]: an [`SignalAction::Order`] arms
//! [`crate::Execution::Paper`] with a [`PriceBracket`] in place of the
//! projected multiples.

use rust_decimal::Decimal;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SignalAction {
    /// Ring the alarm and place nothing. The default.
    #[default]
    Alarm,
    /// Place a paper market order, protected as the order says.
    Order(SignalOrder),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SignalOrder {
    pub quantity: OrderQuantity,
    /// Stop distance from the entry, in price; zero places no stop.
    pub stop: Decimal,
    /// Take-profit distance from the entry, in price; zero places no target.
    pub gain: Decimal,
}

impl SignalOrder {
    #[must_use]
    pub fn bracket(&self) -> PriceBracket {
        PriceBracket {
            stop: self.stop,
            gain: self.gain,
        }
    }

    /// The order the trader's or a call's words ask for: a quantity, a size
    /// or [`OrderQuantity::TICKET_WORD`], and a stop and gain distance each,
    /// zero when left out.
    ///
    /// # Errors
    /// No quantity, a quantity that is neither a number nor the ticket's
    /// word, or a distance that is not a decimal.
    pub fn parse(
        quantity: Option<&str>,
        stop: Option<&str>,
        gain: Option<&str>,
    ) -> Result<Self, OrderWordsError> {
        let quantity = quantity.ok_or(OrderWordsError::NoQuantity)?;
        let quantity = if quantity
            .trim()
            .eq_ignore_ascii_case(OrderQuantity::TICKET_WORD)
        {
            OrderQuantity::Ticket
        } else {
            let refused = |_| OrderWordsError::Quantity(quantity.to_owned());
            OrderQuantity::Fixed(quantity.trim().parse().map_err(refused)?)
        };
        let distance = |field, text: Option<&str>| {
            text.map_or(Ok(Decimal::ZERO), |text| Self::parse_price(field, text))
        };
        Ok(Self {
            quantity,
            stop: distance("stop", stop)?,
            gain: distance("gain", gain)?,
        })
    }

    /// `text` as the decimal price or distance `field` names.
    ///
    /// # Errors
    /// `text` is not a decimal.
    pub fn parse_price(field: &'static str, text: &str) -> Result<Decimal, OrderWordsError> {
        text.trim().parse().map_err(|_| OrderWordsError::Price {
            field,
            text: text.to_owned(),
        })
    }
}

/// Why words did not make an order, in the words a refusal says.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum OrderWordsError {
    #[error("an order needs a quantity: a size or `{ticket}`", ticket = OrderQuantity::TICKET_WORD)]
    NoQuantity,
    #[error("`quantity` must be a size or `{ticket}`, got `{0}`", ticket = OrderQuantity::TICKET_WORD)]
    Quantity(String),
    #[error("`{field}` must be a decimal price, got `{text}`")]
    Price { field: &'static str, text: String },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OrderQuantity {
    Fixed(Decimal),
    /// Whatever the trader's ticket enters with when the bar closes; the
    /// consumer refreshes it before each closed bar.
    Ticket,
}

impl OrderQuantity {
    /// The word a trader or a call types for [`Self::Ticket`].
    pub const TICKET_WORD: &str = "ticket";
}

/// Fixed protective distances from the entry, in price units. The order is
/// placed bracketed off the price the kernel enters from — the trigger bar's
/// reference for a market entry, the cut edge for a retest limit — and both
/// legs are re-priced off the fill when it lands. A distance of zero or less
/// places no leg on that side.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PriceBracket {
    pub stop: Decimal,
    pub gain: Decimal,
}
