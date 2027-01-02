//! A position no stop order covers, on the chart and at the app's close. It only informs:
//! no gate asks it, nothing is sent.

use quantick_engine::Side;
use rust_decimal::Decimal;

use super::PluginCore;
use super::orders::{Stage, Tracked};

pub const NO_STOP_ORDER: &str = "THIS POSITION HAS NO STOP ORDER AT THE BROKER";
pub const NO_STOP_NO_LINK: &str = "THIS POSITION HAS NO STOP AT THE BROKER as far as known, and no stop can be set now - use the broker's own terminal";
pub const STOP_SHORT: &str = "THE STOP ORDERS AT THE BROKER COVER LESS THAN THIS POSITION";
pub const STOP_NOT_KNOWN: &str = "whether this position has a stop at the broker is NOT KNOWN yet";

/// Said on a close, behind the contract. Fixed words, as the same ones said again let
/// the app leave.
pub const CLOSE_NO_STOP: &str =
    "NO CONFIRMED STOP at the broker for all of this position. Close again to leave anyway.";
pub const CLOSE_STOP_NOT_KNOWN: &str =
    "whether the open position has a stop at the broker is NOT KNOWN. Close again to leave anyway.";
pub const CLOSE_POSITION_NOT_KNOWN: &str = "whether a position is open and has a stop at the broker is NOT KNOWN. Close again to leave anyway.";
pub const CLOSE_PAIR: &str = "the stop and target at the broker are not linked. With quantick closed, the one left can open a position. Cancel one, or close the window again to leave";
pub const CLOSE_UNSETTLED: &str = "an order is not settled at the broker, and if it fills after quantick closes, quantick sets no stop for it. Close again to leave anyway.";
pub const CLOSE_LAST_SEEN: &str = "last seen with an open position at the broker, and quantick knows no stop for all of it. Close again to leave anyway.";

/// Whether the broker was seen holding `one` as a stop that closes on `side`. A cancel
/// it refused leaves it there; one it never answered may have taken it.
fn holds(one: &Tracked, side: Side) -> bool {
    let refused = one.cancel_failed && one.cancel_unanswered.is_none();
    let kept = one.stage() == Stage::Working && (!one.cancelled || refused);
    one.is_stop() && one.side() == side && kept && !one.triggered
}

impl PluginCore {
    /// Why quantick should not close without a word: a stop the broker is not known to
    /// hold, an unsettled entry or an unlinked pair. Unlike on the chart, a stop only
    /// on its way does not count.
    #[must_use]
    pub fn close_warning(&self) -> Option<String> {
        let here = self.symbol().unwrap_or_default();
        let say = |what: &str| Some(format!("{here}: {what}"));
        let theirs = |closes: Side| {
            (self.foreign_stops.iter())
                .filter(move |(side, _)| *side == closes)
                .map(|(_, left)| *left)
        };
        if let Some(open) = self.book.position() {
            let closes = open.side.opposite();
            let ours = self.set_here().filter(|one| holds(one, closes));
            let covered = (ours.map(|one| one.left().quantity))
                .chain(theirs(closes))
                .fold(Decimal::ZERO, Decimal::saturating_add);
            if covered < open.quantity {
                // Named, so that a position turned round is said again.
                let held = if open.side == Side::Buy {
                    "long"
                } else {
                    "short"
                };
                return Some(format!("{here} ({held}): {CLOSE_NO_STOP}"));
            }
        }
        if self.unknown && self.symbol().is_some() {
            return say(if self.last_known.is_some() {
                CLOSE_STOP_NOT_KNOWN
            } else {
                CLOSE_POSITION_NOT_KNOWN
            });
        }
        // On any contract: leaving a chart does not settle what was sent from it.
        let unsettled = |one: &&Tracked| {
            one.stage().is_shown() && one.is_on(self.named.as_ref()) && one.is_unsettled_entry()
        };
        if let Some(one) = self.orders.values().find(unsettled) {
            return Some(format!("{}: {CLOSE_UNSETTLED}", one.symbol));
        }
        // The book speaks for the contract shown once it took in what was said of it.
        let booked = self.said_net.is_none() && self.unbooked.is_empty();
        let taken = self.baselined && !self.unknown && booked;
        let read = self.symbol().filter(|_| taken);
        let bare = |(contract, net): &(&String, &Decimal)| {
            let closes = if net.is_sign_positive() {
                Side::Sell
            } else {
                Side::Buy
            };
            let stops = (self.orders.values())
                .filter(|one| self.is_at(one, contract) && holds(one, closes));
            let shown = self.symbol() == Some(contract.as_str());
            let covered = (stops.map(|one| one.left().quantity))
                .chain(theirs(closes).filter(|_| shown))
                .fold(Decimal::ZERO, Decimal::saturating_add);
            read != Some(contract.as_str()) && covered < net.abs()
        };
        // The broker's last net there, alone and with what filled since: it may have them.
        let mut nets = self.open_on.clone();
        for (contract, filled) in &self.unnetted {
            let net = nets.entry(contract.clone()).or_default();
            *net = net.saturating_add(*filled);
        }
        if let Some((contract, _)) = self.open_on.iter().chain(&nets).find(bare) {
            return Some(format!("{contract}: {CLOSE_LAST_SEEN}"));
        }
        let apart = (self.protection.wants.keys()).find(|at| self.pair_is_apart_at(at));
        apart.map(|contract| format!("{contract}: {CLOSE_PAIR}"))
    }

    /// Said where [`PluginCore::stop_trouble`] is not. Stops placed outside count.
    pub(super) fn bare(&self) -> Option<&'static str> {
        if self.unknown || !self.baselined {
            return None;
        }
        let open = self.book.position()?;
        let closes = open.side.opposite();
        let ours = self
            .set_here()
            .filter(|one| one.is_stop() && one.side() == closes)
            .map(|one| one.left().quantity);
        let theirs = self
            .foreign_stops
            .iter()
            .filter(|(side, _)| *side == closes);
        let covered = ours
            .chain(theirs.map(|(_, left)| *left))
            .fold(Decimal::ZERO, Decimal::saturating_add);
        if covered >= open.quantity {
            return None;
        }
        let unread = self.reached() && !self.is_read();
        Some(if self.inferred || unread {
            STOP_NOT_KNOWN
        } else if !covered.is_zero() {
            STOP_SHORT
        } else if self.reached() {
            NO_STOP_ORDER
        } else {
            NO_STOP_NO_LINK
        })
    }

    /// `sentence` of a stop that is not there, as it reads while nothing reaches the
    /// broker: nothing is on its way then, and nothing can be set.
    pub(super) fn unless_cut_off(&self, sentence: &'static str) -> &'static str {
        if self.reached() {
            sentence
        } else if self.inferred {
            STOP_NOT_KNOWN
        } else {
            NO_STOP_NO_LINK
        }
    }

    /// Whether pressing "set the stop again" has anything to do.
    #[must_use]
    pub fn has_stop_to_set_again(&self) -> bool {
        self.want().is_some_and(|want| want.stop.is_some()) || self.stop_trouble().is_some()
    }

    /// The sentence to toast; an uncovered position once a side, until covered or cut off.
    pub(super) fn sentence_due(&mut self) -> Option<&'static str> {
        if !self.reached() {
            self.bare_told.clear();
        }
        if let Some(sentence) = self.stop_trouble() {
            return Some(sentence);
        }
        let bare = self.bare();
        let covered = bare.is_none() && self.is_read() && !self.unknown;
        if let Some(symbol) = self.symbol().filter(|_| covered).map(str::to_owned) {
            self.bare_told.remove(&symbol);
        }
        let told = self.symbol().and_then(|symbol| self.bare_told.get(symbol));
        let side = self.book.position().map(|open| open.side);
        bare.filter(|said| {
            *said != STOP_NOT_KNOWN && told.copied() != side.map(|side| (side, *said))
        })
    }

    /// `sentence` was toasted.
    pub(super) fn toasted(&mut self, sentence: &'static str) {
        let open = self.book.position().map(|open| open.side);
        let uncovered = [NO_STOP_ORDER, STOP_SHORT].contains(&sentence);
        if let Some((to, side)) = self.mapped.as_ref().zip(open).filter(|_| uncovered) {
            self.bare_told.insert(to.symbol.clone(), (side, sentence));
        }
    }
}
