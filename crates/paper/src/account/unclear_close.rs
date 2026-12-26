//! A flatten pressed over a close nobody answered: the first press closes what
//! that close does not cover and warns of the rest, the next one sends another
//! close for it.
//!
//! Two presses are two only when they are the same hand's and the first one's
//! warning was painted (or, for an agent, answered) before the second, which
//! goes beside the closes it warned about and no other. The warning holds for
//! [`WARNING_HOLDS_MS`] on the symbol and account it was given for, and ends
//! with the link. What is unclear is the venue's to say
//! ([`quantick_trading::BrokerVenue::unclear_closes`]).

use quantick_trading::{FLATTEN_AGAIN, TradeOrigin, VenueEvent, VenueNotice};

use super::{AccountNotice, PaperAccount, ToastKind};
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
    /// The toast that says it.
    toast: AccountNotice,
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
        let answered = (self.asked_flatten.warned.as_ref()).filter(|warned| {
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
        });
        let beside = answered.map_or(&[][..], |warned| &warned.closes);
        let events = self.venue.flatten_by_hand(beside);
        let warning = events.iter().find_map(|event| {
            let (kind, said) = match event {
                VenueEvent::Rejected(reason) => (ToastKind::of_refusal(reason), reason.to_string()),
                VenueEvent::Notice(notice) => (ToastKind::of_notice(notice), notice.to_string()),
                _ => return None,
            };
            (kind == ToastKind::FlattenAgain).then_some(said)
        });
        let refused = (events.iter()).any(|event| matches!(event, VenueEvent::Rejected(_)));
        match warning {
            Some(said) => {
                let word = self.route_kind().word();
                self.asked_flatten.warned = Some(Warned {
                    hand: self.asked_flatten.hand.clone(),
                    symbol: self.symbol.clone(),
                    account,
                    closes,
                    at_ms: now_ms,
                    toast: AccountNotice {
                        kind: ToastKind::FlattenAgain,
                        words: format!("{word}: {said}"),
                    },
                    painted: false,
                });
            }
            // Nothing went out: the warning still stands.
            None if refused => {}
            None => self.asked_flatten.warned = None,
        }
        self.handle_events(events.clone());
        events
    }

    /// The window painted `words` as a toast of `kind`. A toast still waiting is
    /// not on screen, and another one took the warning's place. Both are
    /// compared, so the same warning from another chart counts (#2618).
    pub fn toast_painted(&mut self, kind: ToastKind, words: &str) {
        if let Some(warned) = &mut self.asked_flatten.warned
            && self.outbox.toast.is_none()
        {
            warned.painted = kind == warned.toast.kind && words == warned.toast.words;
        }
    }

    /// `notice` as the one toast says it: while the trader's warning holds, a
    /// fill or a refusal does not take it off the screen.
    pub(super) fn with_warning(&mut self, notice: AccountNotice) -> AccountNotice {
        let unclear = (self.broker()).map_or_else(Vec::new, |broker| broker.unclear_closes());
        let asked = &mut self.asked_flatten;
        let Some(warned) = (asked.warned.as_mut()).filter(|warned| {
            warned.hand == TradeOrigin::Trader
                && warned.symbol == self.symbol
                && warned.closes.iter().any(|close| unclear.contains(close))
                && (0..WARNING_HOLDS_MS).contains(&asked.now_ms.saturating_sub(warned.at_ms))
        }) else {
            return notice;
        };
        warned.toast = match notice.kind {
            ToastKind::FlattenAgain => notice,
            ToastKind::Note => AccountNotice {
                kind: ToastKind::FlattenAgain,
                words: format!(
                    "{} - an earlier close may still fill: {FLATTEN_AGAIN}",
                    notice.words
                ),
            },
        };
        warned.toast.clone()
    }
}

#[cfg(test)]
#[path = "unclear_close_tests.rs"]
mod tests;
