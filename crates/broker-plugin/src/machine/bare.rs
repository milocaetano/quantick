//! A position no stop order covers: what is said of it, and what the end of a session
//! waits for. It only informs: no gate asks it and it sends nothing.

use quantick_trading::{VenueEvent, VenueRequest};

use super::orders::{Stage, Tracked};
use super::protect::Want;
use super::{PluginCore, refusal};

pub const NO_STOP_ORDER: &str = "THIS POSITION HAS NO STOP ORDER AT THE BROKER";
pub const NO_STOP_NO_LINK: &str = "THIS POSITION HAS NO STOP AT THE BROKER as far as known, and nothing can be sent - use the broker's own terminal";
pub const STOP_NOT_KNOWN: &str = "whether this position has a stop at the broker is NOT KNOWN yet";
pub const LEFT_NO_STOP: &str =
    "quantick closed with a stop still owed: NO STOP at the broker as far as known";

impl PluginCore {
    /// What is said of an open position that no stop order closes, for where
    /// [`PluginCore::stop_trouble`] says nothing. A stop placed outside counts.
    pub(super) fn bare(&self) -> Option<&'static str> {
        if self.unknown || !self.baselined {
            return None;
        }
        let closes = self.book.position()?.side.opposite();
        let ours = |one: &Tracked| one.is_stop() && one.side() == closes;
        if self.set_here().any(ours) || self.foreign_stops.contains(&closes) {
            return None;
        }
        Some(if self.inferred {
            STOP_NOT_KNOWN
        } else if !self.reached() {
            NO_STOP_NO_LINK
        } else if !self.is_read() {
            STOP_NOT_KNOWN
        } else {
            NO_STOP_ORDER
        })
    }

    /// `sentence` of a stop that is not there, as it reads while nothing reaches the
    /// broker: nothing is on its way then, and nothing can be set.
    pub(super) fn unless_cut_off(&self, sentence: &'static str) -> &'static str {
        match () {
            () if self.reached() => sentence,
            () if self.inferred => STOP_NOT_KNOWN,
            () => NO_STOP_NO_LINK,
        }
    }

    /// Whether an entry sent or filled here still lacks the stop it was sent with.
    pub(super) fn owes_a_stop(&self) -> bool {
        let entry = |one: &Tracked| !one.is_protective() && one.bracket().stop_loss().is_some();
        if self.shown().any(entry) {
            return true;
        }
        let Some((want, open)) = self.want().zip(self.book.position()) else {
            return false;
        };
        let coming = |one: &Tracked| {
            one.is_stop() && matches!(one.stage(), Stage::OnItsWay { .. } | Stage::Queued)
        };
        want.stop.is_some()
            && want.side == open.side
            && self.held(true).is_none()
            && (want.due || self.set_here().any(coming))
    }

    /// Whether the app is closing, so that this session is the last.
    pub fn hold_leaving(&mut self, leaving: bool) {
        self.leaving = leaving;
    }

    /// The last session ended with a stop still owed: listed, and said.
    pub(super) fn say_left_without_stop(&mut self, events: &mut Vec<VenueEvent>) {
        if self.leaving && self.owes_a_stop() {
            self.keep(self.place_shown(), LEFT_NO_STOP.to_owned(), false, false);
            events.push(refusal(None, Some(LEFT_NO_STOP), VenueRequest::Stops));
        }
    }

    /// Whether pressing "set the stop again" has anything to do.
    #[must_use]
    pub fn has_stop_to_set_again(&self) -> bool {
        let has = |want: &Want| want.stop.is_some() || want.target.is_some();
        let levels = self.want().is_some_and(has);
        levels || self.stop_trouble().is_some()
    }

    /// The sentence to toast: that of [`PluginCore::stop_trouble`], or of a bare
    /// position that was not told of since it last had a stop or a link.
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
        let told = |symbol| self.bare_told.contains(symbol);
        bare.filter(|said| match *said {
            STOP_NOT_KNOWN => false,
            NO_STOP_ORDER => !self.symbol().is_some_and(told),
            _ => true,
        })
    }
}
