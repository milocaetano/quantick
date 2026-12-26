//! A flatten pressed over a close nobody answered: the first press sends
//! nothing and warns, the next one sends another close.
//!
//! Two presses are two only when they are the same hand's, the first one's
//! warning was painted (or, for an agent, answered) before the second, and no
//! other close became unclear between them. The warning holds for
//! [`WARNING_HOLDS_MS`] on the symbol and account it was given for, and ends
//! with the link. What is unclear is the venue's to say
//! ([`quantick_trading::BrokerVenue::unclear_closes`]).

use quantick_trading::broker::UNCLEAR_CLOSE;
use quantick_trading::{RejectReason, TradeOrigin, VenueEvent, VenueNotice};

use super::PaperAccount;
use crate::route::AccountKey;

/// How long a warning lets the next press send another close.
pub const WARNING_HOLDS_MS: i64 = 10_000;

/// What the next flatten by hand is judged by.
pub(super) struct AskedFlatten {
    /// The last told time.
    pub(super) now_ms: i64,
    /// Whose command runs now.
    pub(super) hand: TradeOrigin,
    warned: Option<Warned>,
}

struct Warned {
    hand: TradeOrigin,
    symbol: String,
    account: Option<AccountKey>,
    /// The closes it warned about.
    closes: Vec<String>,
    at_ms: i64,
    /// The trader had it on screen.
    painted: bool,
}

impl Default for AskedFlatten {
    fn default() -> Self {
        Self {
            now_ms: 0,
            hand: TradeOrigin::Trader,
            warned: None,
        }
    }
}

impl AskedFlatten {
    pub(super) fn tick(&mut self, now_ms: i64, notices: &[VenueNotice]) {
        self.now_ms = now_ms;
        let ends = |said: &VenueNotice| {
            matches!(said, VenueNotice::LinkLost | VenueNotice::AccountChanged)
        };
        if notices.iter().any(ends) {
            self.warned = None;
        }
    }
}

impl PaperAccount {
    /// Close the position and cancel every pending order, as the button, its
    /// key and the named call ask.
    pub fn flatten_by_hand(&mut self) -> Vec<VenueEvent> {
        let broker = self.broker();
        let closes = broker.map_or_else(Vec::new, |broker| broker.unclear_closes());
        let account = broker.and_then(|broker| broker.account().map(AccountKey::of));
        let (now_ms, hand) = (self.asked_flatten.now_ms, &self.asked_flatten.hand);
        let again = (self.asked_flatten.warned.as_ref()).is_some_and(|warned| {
            let waited = now_ms.saturating_sub(warned.at_ms);
            let told = match hand {
                TradeOrigin::Trader => warned.painted,
                // Its answer leaves at the end of the tick that asked.
                TradeOrigin::Agent(_) => waited > 0,
            };
            told && warned.hand == *hand
                && (0..WARNING_HOLDS_MS).contains(&waited)
                && warned.symbol == self.symbol
                && warned.account == account
                && closes.iter().all(|close| warned.closes.contains(close))
        });
        let events = self.venue.flatten_by_hand(again);
        let refused = events.iter().find_map(|event| match event {
            VenueEvent::Rejected(reason) => Some(reason),
            _ => None,
        });
        match refused {
            Some(RejectReason::Blocked(UNCLEAR_CLOSE)) => {
                self.asked_flatten.warned = Some(Warned {
                    hand: self.asked_flatten.hand.clone(),
                    symbol: self.symbol.clone(),
                    account,
                    closes,
                    at_ms: now_ms,
                    painted: false,
                });
            }
            // Nothing went out: the warning still stands.
            Some(_) => {}
            None => self.asked_flatten.warned = None,
        }
        self.handle_events(events.clone());
        events
    }

    /// The window painted `message`. A toast still waiting is not on screen.
    pub fn toast_painted(&mut self, message: &str) {
        let word = self.route_kind().word();
        if let Some(warned) = &mut self.asked_flatten.warned
            && self.outbox.toast.is_none()
            && message == format!("{word}: {UNCLEAR_CLOSE}")
        {
            warned.painted = true;
        }
    }
}

#[cfg(test)]
#[path = "unclear_close_tests.rs"]
mod tests;
