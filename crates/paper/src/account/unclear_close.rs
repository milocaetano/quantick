//! Flatten, Close, Close 50% and Reverse pressed over a close nobody answered:
//! the first press warns, and sends nothing but what a flatten closes beside
//! that close; the next one sends.
//!
//! Two presses are two only when they are the same hand's on the same button
//! and the first one's warning was painted (or, for an agent, answered) before
//! the second, which goes beside the closes it warned about and no other.
//! Another one sent since is warned of once, and then no more. The warning
//! holds for [`WARNING_HOLDS_MS`] on the symbol and account it was given for,
//! and ends with the link. The trader and each agent have their own. What is
//! unclear is the venue's to say
//! ([`quantick_trading::BrokerVenue::unclear_closes`]).

use quantick_trading::broker::UNCLEAR_CLOSE;
use quantick_trading::{
    CloseAmount, FLATTEN_AGAIN, OrderIntent, TradeOrigin, VenueEvent, VenueNotice,
};
use rust_decimal::Decimal;

use super::venues::Venues;
use super::{AccountNotice, PaperAccount, ToastKind};
use crate::route::AccountKey;

/// How long a warning lets the next press send another close.
pub const WARNING_HOLDS_MS: i64 = 10_000;

/// Why a first Close, Close 50% or Reverse sends nothing: [`UNCLEAR_CLOSE`] in
/// that button's words.
pub const CLOSE_WARNING: &str = "nothing was sent: an earlier close got no answer and may still fill - close again to send another";
pub const HALF_WARNING: &str = "nothing was sent: an earlier close got no answer and may still fill - close 50% again to send another";
pub const REVERSE_WARNING: &str = "nothing was sent: an earlier close got no answer and may still fill - reverse again to send it anyway";

/// The buttons that ask, whichever way they are pressed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Press {
    Flatten,
    Close,
    Half,
    Reverse,
}

impl Press {
    const fn warning(self) -> &'static str {
        match self {
            Self::Flatten => UNCLEAR_CLOSE,
            Self::Close => CLOSE_WARNING,
            Self::Half => HALF_WARNING,
            Self::Reverse => REVERSE_WARNING,
        }
    }

    /// How the warning ends: the next press, and what it does.
    const fn again(self) -> &'static str {
        match self {
            Self::Flatten => FLATTEN_AGAIN,
            Self::Close => "close again to send another",
            Self::Half => "close 50% again to send another",
            Self::Reverse => "reverse again to send it anyway",
        }
    }
}

/// What the next press is judged by.
pub(super) struct Asked {
    /// The last told time.
    pub(super) now_ms: i64,
    /// Whose command runs now.
    pub(super) hand: TradeOrigin,
    /// The last warning of each hand.
    warned: Vec<Warned>,
}

struct Warned {
    hand: TradeOrigin,
    press: Press,
    symbol: String,
    account: Option<AccountKey>,
    /// The closes it warned about.
    closes: Vec<String>,
    /// A close sent since the first warning made it warn again: the next press
    /// goes whatever else was sent.
    last: bool,
    at_ms: i64,
    /// The toast that says it.
    toast: AccountNotice,
    /// The trader had it on screen.
    painted: bool,
}

impl Default for Asked {
    fn default() -> Self {
        Self {
            now_ms: 0,
            hand: TradeOrigin::Trader,
            warned: Vec::new(),
        }
    }
}

impl Warned {
    fn holds(&self, now_ms: i64) -> bool {
        (0..WARNING_HOLDS_MS).contains(&now_ms.saturating_sub(self.at_ms))
    }
}

impl Asked {
    pub(super) fn tick(&mut self, now_ms: i64, notices: &[VenueNotice]) {
        self.now_ms = now_ms;
        let ends = |said: &VenueNotice| {
            matches!(said, VenueNotice::LinkLost | VenueNotice::AccountChanged)
        };
        let lost = notices.iter().any(ends);
        self.warned.retain(|warned| !lost && warned.holds(now_ms));
    }

    /// A Reverse refused before it reached the venue: pressing again does not
    /// send it, so nothing says so.
    pub(super) fn forget_reverse(&mut self) {
        let hand = &self.hand;
        (self.warned).retain(|warned| warned.press != Press::Reverse || warned.hand != *hand);
    }

    fn trader(&mut self) -> Option<&mut Warned> {
        (self.warned.iter_mut()).find(|warned| warned.hand == TradeOrigin::Trader)
    }
}

/// What of `events` asks for the same press again.
pub(super) fn asks_again(events: &[VenueEvent]) -> Option<String> {
    events.iter().find_map(|event| {
        let (kind, said) = match event {
            VenueEvent::Rejected(reason) => (ToastKind::of_refusal(reason), reason.to_string()),
            VenueEvent::Notice(notice) => (ToastKind::of_notice(notice), notice.to_string()),
            _ => return None,
        };
        (kind == ToastKind::PressAgain).then_some(said)
    })
}

impl PaperAccount {
    /// Close the position and cancel every pending order, as the button, its
    /// key and the named call ask.
    pub fn flatten_by_hand(&mut self) -> Vec<VenueEvent> {
        let hand = self.asked.hand.clone();
        self.press(Press::Flatten, |venue, beside, _| {
            venue.exit_by_hand(
                |sim| sim.flatten(),
                |broker| broker.flatten_by_hand(&hand, beside),
            )
        })
    }

    /// Exit the open position at the next print; every close button funnels here.
    pub fn close_position(&mut self) -> Vec<VenueEvent> {
        self.press_close(Press::Close, CloseAmount::All)
    }

    /// Close `quantity` of it: Close 50%.
    pub fn close_half(&mut self, quantity: Decimal) -> Vec<VenueEvent> {
        self.press_close(Press::Half, CloseAmount::Partial(quantity))
    }

    /// The close a reversal with nothing left to open still is.
    pub(super) fn close_reversing(&mut self) -> Vec<VenueEvent> {
        self.press_close(Press::Reverse, CloseAmount::All)
    }

    fn press_close(&mut self, press: Press, amount: CloseAmount) -> Vec<VenueEvent> {
        let hand = self.asked.hand.clone();
        self.press(press, |venue, beside, warning| {
            venue.exit_by_hand(
                |sim| sim.close(amount),
                |broker| broker.close_by_hand(&hand, amount, beside, warning),
            )
        })
    }

    /// The one order that turns the position.
    pub(super) fn send_reverse(&mut self, intent: OrderIntent) -> Vec<VenueEvent> {
        self.press(Press::Reverse, |venue, beside, warning| {
            venue.reverse_by_hand(intent, beside, warning)
        })
    }

    /// Whether Reverse waits for something on its way. A close with no answer
    /// is asked about instead.
    #[must_use]
    pub fn reverse_waits(&self) -> bool {
        let broker = self.broker().filter(|_| self.broker_shown());
        0 < broker.map_or_else(
            || self.venue.in_flight(),
            |broker| broker.others_in_flight(),
        )
    }

    /// Run one press: `send` is told the closes whose warning it answers, and
    /// the words to refuse a first one with.
    fn press(
        &mut self,
        press: Press,
        send: impl FnOnce(&mut Venues, &[String], &'static str) -> Vec<VenueEvent>,
    ) -> Vec<VenueEvent> {
        let broker = self.broker();
        let closes = broker.map_or_else(Vec::new, |broker| broker.unclear_closes());
        let account = broker.and_then(|broker| broker.account().map(AccountKey::of));
        let (now_ms, hand) = (self.asked.now_ms, self.asked.hand.clone());
        let answered = (self.asked.warned.iter()).find(|warned| {
            let told = match hand {
                TradeOrigin::Trader => warned.painted,
                // Its answer leaves at the end of the tick that asked.
                TradeOrigin::Agent(_) => now_ms > warned.at_ms,
            };
            told && warned.hand == hand
                && warned.press == press
                && warned.holds(now_ms)
                && warned.symbol == self.symbol
                && warned.account == account
        });
        let repeated = answered.is_some();
        let beside = answered.map_or(
            &[][..],
            |warned| {
                if warned.last { &closes } else { &warned.closes }
            },
        );
        let events = send(&mut self.venue, beside, press.warning());
        let warning = asks_again(&events);
        let refused = (events.iter()).any(|event| matches!(event, VenueEvent::Rejected(_)));
        // Refused, and not by a warning: another button's still stands, and a
        // flatten's own.
        let over =
            |of: Press| warning.is_some() || !refused || (of == press && of != Press::Flatten);
        (self.asked.warned).retain(|warned| warned.hand != hand || !over(warned.press));
        if let Some(said) = warning {
            let word = self.route_kind().word();
            self.asked.warned.push(Warned {
                hand,
                press,
                symbol: self.symbol.clone(),
                account,
                closes,
                last: repeated && refused,
                at_ms: now_ms,
                toast: AccountNotice {
                    kind: ToastKind::PressAgain,
                    words: format!("{word}: {said}"),
                },
                painted: false,
            });
        }
        self.handle_events(events.clone());
        events
    }

    /// The window painted `words` as a toast of `kind`. A toast still waiting is
    /// not on screen, and another one took the warning's place. Both are
    /// compared, so the same warning from another chart counts (#2618).
    pub fn toast_painted(&mut self, kind: ToastKind, words: &str) {
        if self.outbox.toast.is_none()
            && let Some(warned) = self.asked.trader()
        {
            warned.painted = kind == warned.toast.kind && words == warned.toast.words;
        }
    }

    /// `notice` as the one toast says it: while the trader's warning holds, a
    /// fill, a refusal or an agent's own warning does not take it off the
    /// screen.
    pub(super) fn with_warning(&mut self, notice: AccountNotice) -> AccountNotice {
        let unclear = (self.broker()).map_or_else(Vec::new, |broker| broker.unclear_closes());
        let (now_ms, traders) = (self.asked.now_ms, self.asked.hand == TradeOrigin::Trader);
        let Some(warned) = (self.asked.trader()).filter(|warned| {
            warned.symbol == self.symbol
                && warned.closes.iter().any(|close| unclear.contains(close))
                && warned.holds(now_ms)
        }) else {
            return notice;
        };
        match notice.kind {
            ToastKind::PressAgain if traders => warned.toast = notice,
            ToastKind::PressAgain => {}
            ToastKind::Note => {
                let (said, again) = (notice.words, warned.press.again());
                warned.toast.words = format!("{said} - an earlier close may still fill: {again}");
            }
        }
        warned.toast.clone()
    }
}

#[cfg(test)]
#[path = "unclear_close_tests.rs"]
mod tests;
