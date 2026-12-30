//! Leaving the chosen broker venue for the other granted one, only while this
//! one is provably flat. Nothing is armed, closed or cancelled here: the venue
//! is let go, what runs for it ends, and then the host builds the next session
//! ([`BrokerSession::switched`]).

use quantick_trading::reconcile::{Mismatch, MismatchKind};
use quantick_trading::{BrokerVenue, LinkState};

use super::{BrokerSession, RouteHost};
use crate::PaperAccount;
use crate::route::sheet::{AccountRow, RouteTone, RowGesture, RowState};

/// What the session knows about leaving its venue.
#[derive(Default)]
pub(super) struct Switch {
    /// This venue's name.
    here: String,
    /// When this venue was asked for.
    pub(super) asked_ms: Option<i64>,
    /// The other granted venue's name, if one is granted.
    other: Option<String>,
    /// The venue lists own exposure account-wide, so a list it could not read
    /// leaves it unknown.
    account_wide: bool,
    /// The trader chose the other venue; this one is ending.
    pub(super) asked: bool,
    /// Something was seen open at the broker and not read closed since.
    open_seen: bool,
    /// The trader's choice built this session: connect at the first frame.
    connect: bool,
}

/// How long a venue still connecting is not taken for flat: past it, a closed
/// terminal can still be left.
const CONNECT_WAIT_MS: i64 = 10_000;

const KILL_ON: &str = "the kill switch is on";
const DAY_PENDING: &str = "the kill switch has not locked the day yet";
const ARMED: &str = "go back to Simulated first";
const LOST: &str = "what was last seen open at the broker was not read closed: check the terminal";
const CLOSING: &str = "a close is still on its way";
const DOUBT: &str = "an order may be live: check the terminal and acknowledge it";
const MISMATCH: &str = "the broker and the book disagree: acknowledge it first";
const NOT_READ: &str = "the broker has not said yet what is open";
const UNKNOWN: &str = "the broker cannot say what is open";
const OPEN: &str = "a position or an order is open at the broker";
const ELSEWHERE: &str = "a position or an order is open on another symbol";
const UNREAD: &str = "a close has a result not read yet";
const HELD: &str = "a chart still holds the broker";

impl BrokerSession {
    /// The same session with this venue's name and the other granted one's,
    /// listed as a row that changes to it.
    #[must_use]
    pub fn beside(mut self, here: String, other: Option<String>) -> Self {
        self.switch.here = here;
        self.switch.other = other;
        self
    }

    /// The same session over a venue that lists own exposure account-wide.
    #[must_use]
    pub fn account_wide(mut self) -> Self {
        self.switch.account_wide = true;
        self
    }

    /// The trader chose the other venue: let this one go.
    ///
    /// # Errors
    ///
    /// Why this venue is not provably flat, in the trader's words.
    pub(super) fn switch(&mut self, host: &dyn RouteHost) -> Result<(), &'static str> {
        if self.switch.other.is_none() || self.switch.asked {
            return Ok(());
        }
        if let Some(why) = self.leave_block(host) {
            return Err(why);
        }
        self.switch.asked = true;
        self.desk.discard_venue();
        self.desk.connector.begin_end();
        Ok(())
    }

    /// Whether the chosen change can be carried out: everything this
    /// session's connector started has ended.
    #[must_use]
    pub fn switched(&mut self) -> bool {
        self.switch.asked && self.desk.connector.has_ended()
    }

    /// Take over from the session of the venue left. A kill switch pressed
    /// while it ended holds here too.
    pub fn carry(&mut self, from: Self) {
        self.killed |= from.killed;
        // A halt file alone is held by the venue built, never pressed again.
        self.pressed = from.killed;
        self.day_pending = from.day_pending;
        self.desk.sheet_open = from.desk.sheet_open;
        self.switch.connect = true;
        // Painted until the first frame, so the panel does not blink.
        self.sheet = from.sheet;
    }

    /// Whether [`Self::carry`] asks for the venue now, once.
    pub(super) fn take_connect(&mut self) -> bool {
        std::mem::take(&mut self.switch.connect)
    }

    /// Remember what was seen open: a chart closed with the venue in it leaves
    /// nothing to ask, and a venue built after it knows nothing until read.
    pub(super) fn note_open(&mut self, host: &dyn RouteHost) {
        if let Some(venue) = self.desk.venue(host) {
            if !venue.is_idle() {
                self.switch.open_seen = true;
            } else if venue.is_read() {
                self.switch.open_seen = false;
            }
        }
    }

    /// Why this venue may not be left now: the first thing that keeps it from
    /// being provably flat. A lost link is judged by what was read last.
    fn leave_block(&self, host: &dyn RouteHost) -> Option<&'static str> {
        let venue = self.desk.venue(host);
        if self.killed || venue.is_some_and(|venue| venue.halted()) {
            return Some(KILL_ON);
        }
        if self.day_pending {
            return Some(DAY_PENDING);
        }
        if self.desk.route().route().is_broker() {
            return Some(ARMED);
        }
        let Some(venue) = venue else {
            return self.switch.open_seen.then_some(LOST);
        };
        if venue.closes_in_flight() > 0 || venue.exit_waits() || !venue.unclear_closes().is_empty()
        {
            return Some(CLOSING);
        }
        let report = venue.reconcile();
        if venue.doubt_on().is_some() {
            return Some(DOUBT);
        }
        if report.unacked().next().is_some() {
            return Some(MISMATCH);
        }
        let up = venue.link_state() == LinkState::Up;
        if (up && !venue.is_read()) || (unheard(venue) && self.connecting(host)) {
            return Some(NOT_READ);
        }
        if venue.position_unknown() {
            return Some(UNKNOWN);
        }
        let working = !venue.working_orders().is_empty();
        if venue.position().is_some() || working || !venue.is_idle() {
            return Some(OPEN);
        }
        if self.switch.open_seen && !venue.is_read() {
            return Some(LOST);
        }
        let tabs = host.tabs().into_iter();
        let charts: Vec<&PaperAccount> = tabs.filter_map(|key| host.account(key)).collect();
        let kill = venue.kill_bridge();
        let own = |m: &Mismatch| matches!(m.kind, MismatchKind::ExposureElsewhere(_));
        let there = |chart: &&PaperAccount| venue.readout(chart.symbol()).own_open.surely();
        if report.mismatches.iter().any(own) || kill.open_elsewhere || charts.iter().any(there) {
            return Some(ELSEWHERE);
        }
        if report.account_unread || (self.switch.account_wide && kill.own_elsewhere_unknown) {
            return Some(NOT_READ);
        }
        let unread = |chart: &&PaperAccount| {
            chart.left_unread() || venue.readout(chart.symbol()).exit_unread.may_be()
        };
        if charts.iter().any(unread) {
            return Some(UNREAD);
        }
        let held = self.desk.home_tab().is_some() || charts.iter().any(|c| c.broker().is_some());
        held.then_some(HELD)
    }

    /// Whether the venue may still answer: asked for a moment ago, and not
    /// said that it cannot connect.
    fn connecting(&self, host: &dyn RouteHost) -> bool {
        let waits = |at: i64| host.now_ms().saturating_sub(at) < CONNECT_WAIT_MS;
        self.switch.asked_ms.is_some_and(waits) && self.desk.connector.trouble().is_none()
    }

    /// The other venue's row: what a press does, or why it does nothing.
    pub(super) fn switch_row(&self, host: &dyn RouteHost) -> Option<AccountRow> {
        let title = self.switch.other.clone()?;
        let why = self.leave_block(host).filter(|_| !self.switch.asked);
        let left_unread =
            why.is_none() && !self.switch.asked && self.desk.venue(host).is_some_and(unheard);
        let mut subs = vec![
            "Changes the broker. It arms nothing.".to_owned(),
            "The kill switch does not reach it.".to_owned(),
        ];
        subs.extend(why.map(cannot_change));
        if left_unread {
            let here = &self.switch.here;
            subs.push(format!(
                "{here} was not read: a position there is not watched."
            ));
        }
        let off = why.is_some() || self.switch.asked;
        let hint = match (self.switch.asked, off) {
            (true, _) => "changing…",
            (false, true) => "",
            (false, false) => "one click",
        };
        Some(AccountRow {
            title,
            hint: hint.to_owned(),
            subs,
            state: if off {
                RowState::Off
            } else {
                RowState::Enabled
            },
            tone: RouteTone::Sim,
            gesture: RowGesture::Switch,
            progress: None,
        })
    }
}

/// Whether the venue never said what is open at the broker.
fn unheard(venue: &dyn BrokerVenue) -> bool {
    venue.link_state() != LinkState::Up
        && (venue.state_reads() == 0 || venue.link_state() == LinkState::NeverConnected)
}

/// The sentence a refused change of broker shows.
pub(super) fn cannot_change(why: &str) -> String {
    format!("Cannot change broker: {why}.")
}
