//! The ticket's typed form: what the trader wrote in the boxes, and what it
//! says.
//!
//! Text in, values out: the host draws the boxes; reading them (quantity,
//! offsets, stepper, button words) is decided here, so every reader of the
//! ticket reads it one way.

use crate::error::PaperError;
use quantick_engine::Side;
use quantick_engine::display::display_decimal;
use quantick_trading::{Bracket, EntryKind, InstrumentMoney, Position, RejectReason};
use rust_decimal::Decimal;

use crate::account::{TicketForm, side_word};
use crate::format::{Prices, kind_word, side_word_upper};
use crate::order_strategies::{points_text, ticks_of};

/// The three boxes an instrument's money is typed in. While nothing declares
/// the symbol they are the only place what was typed so far is held.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MoneyBoxes {
    pub point_value_text: String,
    pub size_step_text: String,
    pub currency_text: String,
    symbol: String,
    on_file: bool,
}

impl MoneyBoxes {
    /// Call before drawing: empties boxes left over from another symbol or a
    /// removed declaration, and reads the point value and step they stand
    /// for, zero where there is none.
    pub fn follow(
        &mut self,
        symbol: &str,
        on_file: Option<&InstrumentMoney>,
    ) -> (Decimal, Decimal) {
        if self.symbol != symbol || (self.on_file && on_file.is_none()) {
            *self = Self::default();
            self.symbol = symbol.to_owned();
        }
        self.on_file = on_file.is_some();
        let typed = |text: &str| Decimal::from_str_exact(text.trim()).unwrap_or_default();
        on_file.map_or_else(
            || (typed(&self.point_value_text), typed(&self.size_step_text)),
            |money| (money.point_value, money.size_step),
        )
    }

    /// What to save after this frame: `Some(None)` removes the declaration.
    ///
    /// A first declaration waits until no box is being typed in: the smallest
    /// size is taken from the step once, and "1" on the way to "100" is not it.
    #[must_use]
    pub fn declaration(
        &self,
        (point_value, size_step): (Decimal, Decimal),
        on_file: Option<&InstrumentMoney>,
        edited: bool,
        typing: bool,
    ) -> Option<Option<InstrumentMoney>> {
        let typed = (self.currency_text.as_str(), point_value, size_step);
        let money = InstrumentMoney::declared(typed, on_file);
        let due = if on_file.is_some() {
            edited
        } else {
            !typing && money.is_some()
        };
        due.then_some(money)
    }
}

/// The order-entry form, as typed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Ticket {
    pub qty_text: String,
    /// The order type the entry buttons place.
    pub order_type: EntryKind,
    /// The protective stop's distance, in points; empty places none.
    pub stop_offset_text: String,
    /// The profit target's distance, in points; empty places none.
    pub profit_offset_text: String,
    /// What the trader typed for the fixed risk per trade.
    pub risk_amount_text: String,
    /// What the trader typed for the percentage of capital.
    pub risk_percent_text: String,
    /// The instrument's money, as typed.
    pub money: MoneyBoxes,
    /// What the trader typed for the capital in this instrument's currency.
    pub capital_text: String,
}

impl Default for Ticket {
    fn default() -> Self {
        Self {
            qty_text: "1".to_owned(),
            order_type: EntryKind::Market,
            stop_offset_text: String::new(),
            profit_offset_text: String::new(),
            risk_amount_text: String::new(),
            risk_percent_text: String::new(),
            money: MoneyBoxes::default(),
            capital_text: String::new(),
        }
    }
}

impl Ticket {
    /// The form quantity, parsed without side effects — the label builders
    /// peek at it every frame and must not toast.
    #[must_use]
    pub fn quantity_preview(&self) -> Option<Decimal> {
        match self.qty_text.trim().parse::<Decimal>() {
            Ok(quantity) if quantity > Decimal::ZERO => Some(quantity),
            _ => None,
        }
    }

    /// The three typed boxes, read. The quantity carries its own complaint
    /// so that the account can raise it only if it ever reaches the box.
    #[must_use]
    pub fn form(&self) -> TicketForm {
        TicketForm {
            quantity: self.quantity_preview().ok_or_else(|| {
                PaperError::invalid(format!(
                    "quantity must be a positive number - got `{}`",
                    self.qty_text.trim(),
                ))
            }),
            // Both boxes or neither: one that does not parse fails the pair.
            offsets: match (
                parse_offset(&self.stop_offset_text),
                parse_offset(&self.profit_offset_text),
            ) {
                (Ok(stop), Ok(profit)) => Some((stop, profit)),
                _ => None,
            },
        }
    }

    /// The bracket the ticket's offsets describe, or the complaint about the
    /// text that does not parse, shown beside the box after the route's word.
    ///
    /// # Errors
    ///
    /// The sentence naming the offset that is not a positive number.
    pub fn parse_bracket(&self, side: Side, reference: Decimal) -> Result<Bracket, PaperError> {
        let stop_offset = parse_offset(&self.stop_offset_text).map_err(|got| {
            PaperError::invalid(format!(
                "the stop offset must be a positive number of points - got `{}`",
                got.message()
            ))
        })?;
        let profit_offset = parse_offset(&self.profit_offset_text).map_err(|got| {
            PaperError::invalid(format!(
                "the profit offset must be a positive number of points - got `{}`",
                got.message()
            ))
        })?;
        let form = TicketForm {
            quantity: Ok(Decimal::ONE),
            offsets: Some((stop_offset, profit_offset)),
        };
        Ok(form.bracket(side, reference))
    }

    /// The two protective offsets as typed, a box that does not parse reading
    /// as none: what the position card measures its suggestions from.
    #[must_use]
    pub fn offsets(&self) -> (Option<Decimal>, Option<Decimal>) {
        let read = |text: &str| parse_offset(text).ok().flatten();
        (read(&self.stop_offset_text), read(&self.profit_offset_text))
    }

    /// Show both offsets on the instrument's tick grid; a box that is empty
    /// or does not parse is left as typed.
    pub fn snap_offsets(&mut self, tick: Decimal) {
        for text in [&mut self.stop_offset_text, &mut self.profit_offset_text] {
            if let Ok(Some(points)) = parse_offset(text) {
                *text = points_text(ticks_of(points, tick), tick);
            }
        }
    }

    /// The risk per trade decided the size: write it into the quantity box the
    /// whole form already reads, rather than a second number beside it, so the
    /// one quantity on screen is the one that will be sent.
    pub fn follow_derived(&mut self, derived: Option<Decimal>) {
        if let Some(quantity) = derived {
            let text = crate::format::fmt_exact(quantity);
            if self.qty_text != text {
                self.qty_text = text;
            }
        }
    }

    /// Walk the typed quantity by `notches` of `unit`, never below `floor`.
    ///
    /// The step is the instrument's (a fixed 1 is wrong for fractional lots), and
    /// the floor its minimum, so the steppers only land on sizes the venue takes.
    pub fn step_quantity(&mut self, notches: Decimal, unit: Decimal, floor: Decimal) {
        let current = self.quantity_preview().unwrap_or(floor);
        let next = current.saturating_add(notches.saturating_mul(unit));
        if next >= floor {
            // An editable field is read back as the order size: it stays exact.
            self.qty_text = crate::format::fmt_exact(next);
        }
    }

    /// The entry buttons' hover text: the quantity and protective offsets
    /// the press will use, which the toolbar itself has no widgets for.
    #[must_use]
    pub fn entry_hover(&self, side: Side, exits: Option<&str>) -> String {
        let quantity = match self.quantity_preview() {
            Some(qty) => format!("quantity {}", display_decimal(qty)),
            None => "the quantity is not a positive number".to_owned(),
        };
        let bracket = match (
            parse_offset(&self.stop_offset_text),
            parse_offset(&self.profit_offset_text),
        ) {
            (Ok(None), Ok(None)) => "no protective bracket set".to_owned(),
            (Ok(stop), Ok(profit)) => {
                let mut parts = Vec::new();
                if let Some(stop) = stop {
                    parts.push(format!("stop {} pts", display_decimal(stop)));
                }
                if let Some(profit) = profit {
                    parts.push(format!("target {} pts", display_decimal(profit)));
                }
                format!("{} on fill", parts.join(" / "))
            }
            _ => "an offset field needs fixing".to_owned(),
        };
        let bracket = exits.map_or(bracket, str::to_owned);
        let hotkey = match side {
            Side::Buy => "Shift+B",
            Side::Sell => "Shift+S",
        };
        format!(
            "simulated market {} - fills at the next print; {quantity}, {bracket} \
             (Trading tab) · {hotkey}",
            side_word(side),
        )
    }
}

/// The most characters an entry button's face holds (`SELL 0.0012`,
/// `SELL 999999`); both buttons size from it so neither moves.
pub const ENTRY_FACE_MAX_CHARS: usize = 11;

/// The entry button's face: the side and the size it would send (`BUY 5`).
/// The [`entry_label`] disclosure lives in the hover, so the face never grows
/// and moves the button from under the pointer.
///
/// A digit of the size is never cut: past [`ENTRY_FACE_MAX_CHARS`] the side
/// word goes first, and a size too long even alone shows as `SELL …`.
#[must_use]
pub fn entry_face(side: Side, quantity: Option<Decimal>) -> String {
    let word = side_word_upper(side);
    let Some(qty) = quantity else {
        return word.to_owned();
    };
    let size = display_decimal(qty);
    let face = format!("{word} {size}");
    if face.chars().count() <= ENTRY_FACE_MAX_CHARS {
        face
    } else if size.chars().count() <= ENTRY_FACE_MAX_CHARS {
        size
    } else {
        format!("{word} …")
    }
}

/// State-aware entry label: what pressing this side's button would do to
/// the open `position` (`SELL 1 (closes)`, `SELL 5 (reverses to short 4)`),
/// since the toolbar never shows the quantity field. With no `quantity` the
/// bare side word stands in.
#[must_use]
pub fn entry_label(side: Side, quantity: Option<Decimal>, position: Option<&Position>) -> String {
    let word = side_word_upper(side);
    let Some(qty) = quantity else {
        return word.to_owned();
    };
    let qty_text = display_decimal(qty);
    let Some(position) = position else {
        return format!("{word} {qty_text}");
    };
    if position.side == side {
        return format!(
            "{word} {qty_text} (adds to {})",
            display_decimal(position.quantity.saturating_add(qty)),
        );
    }
    match qty.cmp(&position.quantity) {
        std::cmp::Ordering::Less => format!(
            "{word} {qty_text} (closes {qty_text} of {})",
            display_decimal(position.quantity),
        ),
        std::cmp::Ordering::Equal => format!("{word} {qty_text} (closes)"),
        std::cmp::Ordering::Greater => format!(
            "{word} {qty_text} (reverses to {} {})",
            match side {
                Side::Buy => "long",
                Side::Sell => "short",
            },
            display_decimal(qty.saturating_sub(position.quantity)),
        ),
    }
}

/// One resting entry the chart's context menu offers at a clicked price.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ContextEntry {
    pub side: Side,
    pub kind: EntryKind,
    /// The button's words: `BUY 2 limit @ 95`, `?` while the size does not parse.
    pub label: String,
    /// Why this entry cannot rest at the price, in the sim core's own
    /// rejection words; `None` when it can.
    pub refusal: Option<String>,
}

/// The four resting entries at `price` against `mark`: buy and sell, limit and
/// stop. Each that cannot rest there stays listed with its refusal, so the
/// menu teaches the same curriculum the toasts do.
#[must_use]
pub fn context_entries(
    quantity: Option<Decimal>,
    price: Decimal,
    mark: Decimal,
    prices: Prices,
) -> [ContextEntry; 4] {
    let quantity = quantity.map_or_else(|| "?".to_owned(), display_decimal);
    [
        (Side::Buy, EntryKind::Limit),
        (Side::Buy, EntryKind::Stop),
        (Side::Sell, EntryKind::Limit),
        (Side::Sell, EntryKind::Stop),
    ]
    .map(|(side, kind)| ContextEntry {
        side,
        kind,
        label: format!(
            "{} {quantity} {} @ {}",
            side_word_upper(side),
            kind_word(kind),
            prices.order(price),
        ),
        refusal: RejectReason::of_resting(side, kind, price, Some(mark))
            .map(|reason| reason.to_string()),
    })
}

/// Empty means "none"; otherwise a strictly positive decimal.
///
/// # Errors
///
/// The trimmed text, when it is neither empty nor a positive number.
pub fn parse_offset(text: &str) -> Result<Option<Decimal>, PaperError> {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return Ok(None);
    }
    match trimmed.parse::<Decimal>() {
        Ok(value) if value > Decimal::ZERO => Ok(Some(value)),
        _ => Err(PaperError::invalid(trimmed)),
    }
}

/// A protective price the ticket's offset away from the average entry:
/// losing side for a stop, the winning side for a target.
#[must_use]
pub fn offset_price(position: &Position, offset: Decimal, stop: bool) -> Decimal {
    let below = (position.side == Side::Buy) == stop;
    if below {
        position.avg_price.saturating_sub(offset)
    } else {
        position.avg_price.saturating_add(offset)
    }
}
