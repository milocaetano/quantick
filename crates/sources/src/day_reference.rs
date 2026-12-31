//! The price a venue says a market's day is measured from, so a tab can read
//! its day's change. Only a venue supplies one: a crypto venue's 00:00 UTC
//! daily open, an exchange's previous settlement. Nothing here derives one
//! from the tape — a tab without a reference shows no change at all.

use quantick_engine::Trade;
use rust_decimal::Decimal;

/// One UTC day, the span a crypto venue's daily candle covers.
pub const UTC_DAY_MS: i64 = 86_400_000;

/// How far past a print the venue must state another price to outdate it:
/// closer, the print behind that price may still be on its way.
const OUTDATED_AFTER_MS: i64 = 5_000;

/// What the reference price is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DayReferenceKind {
    /// The open of the venue's daily candle, which starts at 00:00 UTC.
    DailyOpen,
    /// The exchange's settlement of the previous session.
    PreviousSettlement,
}

/// A venue-supplied day reference and the market time it holds for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DayReference {
    pub price: Decimal,
    pub kind: DayReferenceKind,
    /// The first market millisecond it holds for.
    pub from_ms: i64,
    /// The first market millisecond it no longer holds for: a print outside
    /// the window gets no change, never one against another session's price.
    pub until_ms: i64,
}

impl DayReference {
    /// The daily open of the UTC day starting at `day_start_ms`.
    #[must_use]
    pub fn daily_open(day_start_ms: i64, price: Decimal) -> Self {
        Self {
            price,
            kind: DayReferenceKind::DailyOpen,
            from_ms: day_start_ms,
            until_ms: day_start_ms.saturating_add(UTC_DAY_MS),
        }
    }

    /// The previous session's settlement, holding for prints from `from_ms`
    /// until `until_ms`: the span the venue vouches it for.
    #[must_use]
    pub fn previous_settlement(price: Decimal, from_ms: i64, until_ms: i64) -> Self {
        Self {
            price,
            kind: DayReferenceKind::PreviousSettlement,
            from_ms,
            until_ms,
        }
    }

    /// Whether the reference holds for a print at `at_ms`.
    #[must_use]
    pub fn covers(&self, at_ms: i64) -> bool {
        (self.from_ms..self.until_ms).contains(&at_ms)
    }

    /// The change from the reference to `last`, printed at `at_ms`, in
    /// percent; `None` when the reference does not hold there or is not a
    /// positive price.
    #[must_use]
    pub fn change_percent(&self, last: Decimal, at_ms: i64) -> Option<Decimal> {
        (self.covers(at_ms) && self.price > Decimal::ZERO)
            .then(|| (last - self.price) / self.price * Decimal::ONE_HUNDRED)
    }
}

/// What a feed has said about its market's price: the venue's day
/// references and decimals, and the most decimals its prices have
/// shown. A tab holds one per feed session.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct VenueQuote {
    /// The two latest day references by window, which never overlap: a
    /// session's and the next one's, sent before the first is done with.
    days: [Option<DayReference>; 2],
    /// The decimals the venue says it quotes the price in.
    pub decimals: Option<u32>,
    /// The most decimals a price has shown, live, backfilled or a venue
    /// candle's, trailing zeros aside: what a price is written in when the
    /// venue never said. Only ever grows.
    pub tape_decimals: u32,
    /// The venue's last price and when it said so, until a live print.
    last: Option<(Decimal, i64)>,
}

impl VenueQuote {
    /// Hold a day reference the venue sent beside the ones held, dropping
    /// any its window overlaps — the newer word on that span — and all but
    /// the two latest; `None` withdraws them all.
    pub fn hold_day(&mut self, reference: Option<DayReference>) {
        let Some(new) = reference else {
            self.days = [None; 2];
            return;
        };
        let apart =
            |held: &DayReference| held.until_ms <= new.from_ms || new.until_ms <= held.from_ms;
        let mut held: Vec<DayReference> = self.days.into_iter().flatten().filter(apart).collect();
        held.push(new);
        held.sort_by_key(|day| day.from_ms);
        let mut latest = held.into_iter().rev();
        let (later, earlier) = (latest.next(), latest.next());
        self.days = [earlier, later];
    }

    /// The day reference whose window covers a print at `at_ms`, if any.
    #[must_use]
    pub fn day_at(&self, at_ms: i64) -> Option<&DayReference> {
        self.days.iter().flatten().find(|day| day.covers(at_ms))
    }

    /// Hold the last price the venue states ahead of the first live print.
    pub fn hold_last(&mut self, price: Decimal, at_ms: i64) {
        self.last = Some((price, at_ms));
    }

    /// A live print is the current price, whatever the venue said before it.
    pub fn observe_live(&mut self, price: Decimal) {
        self.last = None;
        self.observe_price(price);
    }

    /// Whether the venue stated another price after `newest`, the tape's
    /// newest print: the tape stops early, and its price is an old one.
    #[must_use]
    pub fn outdates(&self, newest: &Trade) -> bool {
        self.last.is_some_and(|(price, at_ms)| {
            price != newest.price && at_ms.saturating_sub(newest.timestamp_ms) >= OUTDATED_AFTER_MS
        })
    }

    /// Fold one price into [`Self::tape_decimals`]: each is folded once, as
    /// it arrives. One modulo on the settled path: a price padded past the
    /// decimals already seen (a venue's `76200.01000000`) normalizes only when
    /// the padding hides a new digit.
    pub fn observe_price(&mut self, price: Decimal) {
        let (scale, seen) = (price.scale(), self.tape_decimals);
        let unit = 10_i128.checked_pow(scale.saturating_sub(seen));
        if scale > seen && unit.is_some_and(|unit| price.mantissa() % unit != 0) {
            self.tape_decimals = price.normalize().scale();
        }
    }
}

/// The start of the UTC day holding `at_ms`.
#[must_use]
pub fn utc_day_start(at_ms: i64) -> i64 {
    at_ms.div_euclid(UTC_DAY_MS) * UTC_DAY_MS
}

#[cfg(test)]
#[path = "day_reference_tests.rs"]
mod day_reference_tests;
