//! Exits as a hand presses them (`quantick_trading::BrokerVenue`): a close in doubt may
//! still fill, so a hand is asked before another goes beside it. The kill switch and
//! the trading lock have nobody to ask, and press [`PluginCore::flatten`].

use quantick_trading::broker::UNCLEAR_CLOSE;
use quantick_trading::{CloseAmount, OrderId, TradeOrigin, VenueEvent, VenueNotice};

use super::PluginCore;
use super::exit::{Close, Exit, Waiting, goes};

impl PluginCore {
    /// A flatten as a hand presses it. Over closes in doubt that he was not asked
    /// about, only what no close covers goes, and the rest when he presses again.
    pub fn flatten_by_hand(&mut self, hand: &TradeOrigin, beside: &[String]) -> Vec<VenueEvent> {
        let events = self.flatten_over(hand, beside);
        self.warned(events)
    }

    fn flatten_over(&mut self, hand: &TradeOrigin, beside: &[String]) -> Vec<VenueEvent> {
        if self.unclear_closes().is_empty() {
            return self.press(Exit::Flatten, Some(hand));
        }
        let mut events = self.take_back(hand);
        if self.knows_all_unclear(beside) {
            events.extend(self.press_now(&Exit::Flatten));
            return events;
        }
        let rest = Close::default();
        let open = self.book.position().map(|open| open.quantity);
        let (Some(open), Ok((_, closing))) = (open, self.close_size(&rest)) else {
            events.extend(Self::blocked(UNCLEAR_CLOSE));
            return events;
        };
        let resting: Vec<OrderId> = self.working.iter().map(|order| order.id).collect();
        for id in resting {
            events.extend(self.cancel(id));
        }
        let sent = self.press_now(&Exit::Close(rest));
        if sent.iter().all(goes) {
            let covered = open.saturating_sub(closing);
            events.push(VenueEvent::Notice(VenueNotice::ClosedBeside {
                closing,
                covered,
            }));
        }
        events.extend(sent);
        events
    }

    /// A close as a hand presses it. Over closes in doubt that he was not asked about
    /// it is refused with `warning`, or with why it would not go anyway.
    pub fn close_by_hand(
        &mut self,
        hand: &TradeOrigin,
        amount: CloseAmount,
        beside: &[String],
        warning: &'static str,
    ) -> Vec<VenueEvent> {
        let mut close = Close::of(amount);
        close.beside = self.unclear_closes();
        if close.beside.is_empty() {
            return self.press(Exit::Close(close), Some(hand));
        }
        let mut events = self.take_back(hand);
        events.extend(match self.close_size(&close) {
            Ok(_) if self.knows_all_unclear(beside) => self.press_now(&Exit::Close(close)),
            Ok(_) => Self::blocked(warning),
            Err(sentence) => Self::blocked(sentence),
        });
        events
    }

    /// Whether every close in doubt here is one of `beside`.
    fn knows_all_unclear(&self, beside: &[String]) -> bool {
        (self.unclear_closes().iter()).all(|close| beside.contains(close))
    }

    /// The exit that `hand` left waiting is not sent later beside this press.
    fn take_back(&mut self, hand: &TradeOrigin) -> Vec<VenueEvent> {
        let mut events = Vec::new();
        let its = |waiting: &Waiting| waiting.hand.as_ref() == Some(hand);
        if self.waiting.as_ref().is_some_and(its) {
            self.drop_waiting(&mut events);
        }
        events
    }
}
