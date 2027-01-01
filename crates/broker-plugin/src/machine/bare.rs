//! A position no stop order covers. It only informs: no gate asks it, nothing is sent.

use rust_decimal::Decimal;

use super::PluginCore;

pub const NO_STOP_ORDER: &str = "THIS POSITION HAS NO STOP ORDER AT THE BROKER";
pub const NO_STOP_NO_LINK: &str = "THIS POSITION HAS NO STOP AT THE BROKER as far as known, and no stop can be set now - use the broker's own terminal";
pub const STOP_SHORT: &str = "THE STOP ORDERS AT THE BROKER COVER LESS THAN THIS POSITION";
pub const STOP_NOT_KNOWN: &str = "whether this position has a stop at the broker is NOT KNOWN yet";

impl PluginCore {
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
