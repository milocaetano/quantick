//! The two venues an account can route to, and which one orders go to.
//!
//! The simulator is always there. A broker venue is attached when a broker
//! route is armed and stays *parked* after the route returns to the simulator
//! while it still holds a position or orders. Everything that reads "the
//! venue" reads the one orders go to, through `Deref`. There is no `DerefMut`: an
//! order reaches a venue through [`Venues::submit`] or [`Venues::act`] only, so
//! none can skip the wait for a venue that is away.

use std::collections::BTreeSet;
use std::ops::Deref;
use std::path::PathBuf;

use quantick_engine::{Side, Trade};
use quantick_sim::history;
use quantick_trading::reconcile::Mismatch;
use quantick_trading::{
    AccountFacts, Book, Bracket, BracketTarget, BrokerVenue, CloseAmount, ClosedTrade, Command,
    FillCosts, LinkState, Order, OrderId, OrderIntent, Position, RejectReason, TradeMode,
    TradeOrigin, TradingVenue, VenueEvent, VenueNotice,
};
use rust_decimal::Decimal;

use super::PaperAccount;
use super::reducing::Reducing;
use crate::route::{AccountKey, READING_BLOCK, Route, UNREAD_BLOCK, UNREAD_ENTRY_BLOCK};
use quantick_engine::civil::sanitize_symbol;

/// The folder broker round trips are journaled under, beside the paper one:
/// a practice fill and a broker fill never share a file.
pub use crate::report::journals::BROKER_TRADES_FOLDER;

pub(crate) struct Venues {
    sim: Box<dyn TradingVenue>,
    broker: Option<Guarded>,
    /// Why this chart stands by for a broker route armed on another: a new
    /// entry here is refused with it rather than filled by the simulator.
    standby: Option<&'static str>,
    /// The broker venue left this asset before the result of a close here was
    /// read.
    unread: bool,
    /// The venue this chart waits for reads another's result; anything but an
    /// entry pressed here meanwhile is refused aloud and calls it back at once.
    reading: bool,
    exit_asked: bool,
    /// The simulator's orders that went because they only reduced.
    reducing: Reducing,
}

/// An attached broker venue and whether orders are routed to it. Parked, it
/// still serves reads and risk-reducing writes (close, cancel, protective
/// price) but refuses a new entry: the trader chose the simulator.
pub(crate) struct Guarded {
    venue: Box<dyn BrokerVenue>,
    routed: bool,
    /// The route is reconnecting: every write is refused in its words.
    held: bool,
    /// Another chart has a result not read yet: entries wait for it.
    entries_wait: bool,
    /// What kind the last account seen was: a position kept on screen while
    /// none can be read is still that one's.
    kind: Option<Route>,
    /// The logins something was open on when each was last read: only a new
    /// read of the same login finding nothing takes one off.
    exposed: BTreeSet<AccountKey>,
    /// The position last noted open before any mode was read.
    unread_open: Option<(AccountKey, Noted)>,
    /// The state count at the last look, and whether a request's outcome was
    /// lost since: a read then proves nothing yet.
    reads: u64,
    doubt: bool,
    /// The trader went back to the simulator with it open: the tab is free.
    let_go: bool,
    /// What the route must hear about the link and the account, from whichever
    /// call drained it, until [`PaperAccount::poll_broker`] hands it over.
    for_route: Vec<VenueNotice>,
    /// Its orders that went because they only reduced.
    reducing: Reducing,
}

/// A position as far as two reads can tell it is the same one.
type Noted = (Side, Decimal, Decimal);

fn noted(position: &Position) -> Noted {
    (position.side, position.quantity, position.avg_price)
}

/// The key of `facts`' login and server while no mode was read.
fn unread_key(facts: &AccountFacts) -> AccountKey {
    let mut unread = facts.clone();
    unread.trade_mode = TradeMode::Unknown;
    AccountKey::as_read(&unread)
}

/// Notices kept for the route at most; the route reads them every frame.
const ROUTE_NOTICE_CAP: usize = 16;

impl Guarded {
    /// Keep the notices the route acts on, and pass `events` through.
    fn keep(&mut self, events: Vec<VenueEvent>) -> Vec<VenueEvent> {
        for event in &events {
            if let VenueEvent::Notice(
                notice @ (VenueNotice::LinkLost
                | VenueNotice::AccountChanged
                | VenueNotice::AccountRefused(_)),
            ) = event
            {
                if self.for_route.len() == ROUTE_NOTICE_CAP {
                    self.for_route.remove(0);
                }
                self.for_route.push(notice.clone());
            }
        }
        self.note_open(&events);
        events
    }

    /// Remember that something is open, or that `events` lost an answer.
    fn note_open(&mut self, events: &[VenueEvent]) {
        let lost = |event: &VenueEvent| {
            matches!(
                event,
                VenueEvent::Notice(VenueNotice::OutcomeUnknown { .. })
            )
        };
        self.doubt |= events.iter().any(lost);
        self.kind = (self.venue.account())
            .map(|facts| crate::route::of_mode(facts.trade_mode))
            .or(self.kind);
        if let Some(facts) = self.venue.account() {
            let open = self.venue.position().map(noted);
            let unread = unread_key(facts);
            // The first read of a mode that shows the very position noted
            // before it tells that it was this account's. Anything else leaves
            // it to a real account's flat read.
            if facts.trade_mode != TradeMode::Unknown
                && self.venue.is_read()
                && let Some((_, before)) = self.unread_open.take_if(|(of, _)| *of == unread)
                && open == Some(before)
                && self.exposed.remove(&unread)
            {
                self.exposed.insert(AccountKey::as_read(facts));
            }
            if !self.venue.is_idle() {
                self.exposed.insert(AccountKey::as_read(facts));
                if facts.trade_mode == TradeMode::Unknown {
                    self.unread_open = open.map(|open| (unread, open));
                }
            }
        }
    }

    /// A new read of a login with nothing open there takes it off.
    fn note_read(&mut self) {
        let read = self.venue.state_reads();
        let fresh = std::mem::replace(&mut self.reads, read) != read;
        let doubt = std::mem::take(&mut self.doubt);
        if fresh
            && !doubt
            && self.venue.is_read()
            && self.venue.is_idle()
            && let Some(facts) = self.venue.account()
        {
            self.exposed.remove(&AccountKey::as_read(facts));
            // What was noted before any mode was read counts as real money.
            if facts.named_mode() == TradeMode::Real {
                self.exposed.remove(&unread_key(facts));
            }
        }
    }

    /// Whether a position or an order is open there, or may be as last read.
    fn exposed(&self) -> bool {
        !self.venue.is_idle() || !self.exposed.is_empty()
    }

    /// Every write refused while the route reconnects.
    fn refused(&self) -> Option<Vec<VenueEvent>> {
        self.held.then(|| {
            vec![VenueEvent::Rejected(RejectReason::Blocked(
                RECONNECTING_BLOCK,
            ))]
        })
    }
}

/// Why every write is refused while the route reconnects.
pub const RECONNECTING_BLOCK: &str = crate::route::Refusal::Reconnecting.sentence();

fn standby_refusal(why: &'static str) -> Vec<VenueEvent> {
    vec![VenueEvent::Rejected(RejectReason::Blocked(why))]
}

/// Why an entry is refused while the broker venue is parked with exposure.
pub const PARKED_ENTRY_BLOCK: &str = "orders are still open at the broker - close them, or arm the account again, before trading here";

impl Venues {
    /// Orders placed on the account are the trader's own until a call says
    /// otherwise ([`PaperAccount::set_origin`]).
    pub(crate) fn new(mut sim: Box<dyn TradingVenue>) -> Self {
        sim.set_origin(TradeOrigin::Trader);
        Self {
            sim,
            broker: None,
            standby: None,
            unread: false,
            reading: false,
            exit_asked: false,
            reducing: Reducing::default(),
        }
    }

    /// Why the chart stands by for a broker route armed elsewhere, if it does.
    pub(super) fn standing_by(&self) -> Option<&'static str> {
        self.standby.filter(|_| !self.broker_shown())
    }

    /// Send a new entry to the venue on the chart, unless the chart stands
    /// by for a broker route armed elsewhere: then nothing reaches any venue.
    pub(crate) fn submit(&mut self, intent: OrderIntent) -> Vec<VenueEvent> {
        if let Some(why) = self.standing_by() {
            return standby_refusal(why);
        }
        self.shown_mut().submit(intent)
    }

    /// Why nothing but an entry goes out now: the venue is away for a moment,
    /// or it is here with nothing to act on because it was not read yet. What
    /// it shows as open or working, read or not, is its own to answer for.
    fn waits(&mut self) -> Option<&'static str> {
        if self.reading && self.standing_by().is_some() {
            self.exit_asked = true;
            return Some(READING_BLOCK);
        }
        let broker = self.broker.as_ref().filter(|broker| broker.routed)?;
        let venue = &broker.venue;
        let orders =
            !venue.working_orders().is_empty() || venue.in_flight() > venue.closes_in_flight();
        let open = venue.position().is_some() || venue.position_unknown();
        if venue.is_read() || open || orders {
            return None;
        }
        if broker.held {
            return Some(RECONNECTING_BLOCK);
        }
        let there = venue.link_state() == LinkState::Up && venue.account().is_some();
        let own = venue.entry_block().filter(|_| !there);
        Some(own.unwrap_or(UNREAD_BLOCK))
    }

    /// Do anything but an entry on the venue on the chart, once it is there.
    pub(crate) fn act(
        &mut self,
        act: impl FnOnce(&mut dyn TradingVenue) -> Vec<VenueEvent>,
    ) -> Vec<VenueEvent> {
        match self.waits() {
            Some(why) => standby_refusal(why),
            None => act(self.shown_mut()),
        }
    }

    /// An exit as a hand presses it, on the venue shown: `ask` the broker, or
    /// `act` on the simulator, which loses no answer.
    pub(super) fn exit_by_hand(
        &mut self,
        act: impl FnOnce(&mut dyn TradingVenue) -> Vec<VenueEvent>,
        ask: impl FnOnce(&mut dyn BrokerVenue) -> Vec<VenueEvent>,
    ) -> Vec<VenueEvent> {
        if let Some(why) = self.waits() {
            return standby_refusal(why);
        }
        let shown = self.broker_shown();
        let Some(broker) = self.broker.as_mut().filter(|_| shown) else {
            return act(self.sim.as_mut());
        };
        if let Some(refused) = broker.refused() {
            return refused;
        }
        let events = ask(broker.venue.as_mut());
        broker.keep(events)
    }

    /// The order that turns the position, as a hand presses it: held as any
    /// entry ([`Self::submit`]).
    pub(super) fn reverse_by_hand(
        &mut self,
        intent: OrderIntent,
        beside: &[String],
        warning: &'static str,
    ) -> Vec<VenueEvent> {
        if let Some(why) = self.standing_by() {
            return standby_refusal(why);
        }
        let shown = self.broker_shown();
        match self.broker.as_mut().filter(|_| shown) {
            Some(broker) => broker.enter(|venue| venue.reverse_by_hand(intent, beside, warning)),
            None => self.sim.submit(intent),
        }
    }

    /// Carry out `command`; an entry is held as [`Self::submit`] holds it, the
    /// rest as [`Self::act`] does.
    pub(crate) fn dispatch(&mut self, command: Command) -> Vec<VenueEvent> {
        let entry = matches!(
            command,
            Command::PlaceMarket { .. } | Command::PlaceLimit { .. } | Command::PlaceStop { .. }
        );
        if let Some(why) = self.standing_by().filter(|_| entry) {
            return standby_refusal(why);
        }
        if entry {
            return command.dispatch(self.shown_mut());
        }
        self.act(|venue| command.dispatch(venue))
    }

    /// Show the venue a print; see [`TradingVenue::on_trade`].
    pub(crate) fn on_trade(&mut self, trade: &Trade) -> Vec<VenueEvent> {
        self.shown_mut().on_trade(trade)
    }

    pub(crate) fn seed(&mut self, trade: &Trade) {
        self.shown_mut().seed(trade);
    }

    pub(crate) fn reset(&mut self) -> Vec<VenueEvent> {
        self.shown_mut().reset()
    }

    /// The venue orders go to, read-only.
    pub(crate) fn active(&self) -> &dyn TradingVenue {
        &**self
    }

    /// The venue itself, past every wait: for this file and the tests' own hand.
    pub(super) fn shown_mut(&mut self) -> &mut dyn TradingVenue {
        if self.broker_shown()
            && let Some(broker) = self.broker.as_mut()
        {
            return broker;
        }
        self.sim.as_mut()
    }

    /// The orders of the venue shown that went because they only reduced.
    pub(super) fn reducing(&self) -> &Reducing {
        match self.broker.as_ref().filter(|_| self.broker_shown()) {
            Some(broker) => &broker.reducing,
            None => &self.reducing,
        }
    }

    pub(super) fn reducing_mut(&mut self) -> &mut Reducing {
        let shown = self.broker_shown();
        match self.broker.as_mut().filter(|_| shown) {
            Some(broker) => &mut broker.reducing,
            None => &mut self.reducing,
        }
    }

    /// Latch the simulator and the broker venue, routed or parked; only the
    /// shown venue's answer comes back.
    fn kill(&mut self) -> Vec<VenueEvent> {
        let shown = self.broker_shown();
        let sim = self.sim.halt();
        let broker = self.broker.as_mut().map(TradingVenue::halt);
        broker.filter(|_| shown).unwrap_or(sim)
    }

    fn broker_shown(&self) -> bool {
        self.broker
            .as_ref()
            .is_some_and(|broker| broker.routed || !broker.venue.is_idle())
    }
}

impl Deref for Venues {
    type Target = dyn TradingVenue;

    fn deref(&self) -> &Self::Target {
        match &self.broker {
            Some(broker) if self.broker_shown() => broker,
            _ => self.sim.as_ref(),
        }
    }
}

impl Guarded {
    /// Send an entry with `send`, unless the route holds entries.
    fn enter(
        &mut self,
        send: impl FnOnce(&mut dyn BrokerVenue) -> Vec<VenueEvent>,
    ) -> Vec<VenueEvent> {
        if let Some(refused) = self.refused() {
            return refused;
        }
        if !self.routed {
            return vec![VenueEvent::Rejected(RejectReason::Blocked(
                PARKED_ENTRY_BLOCK,
            ))];
        }
        if self.entries_wait {
            return standby_refusal(UNREAD_ENTRY_BLOCK);
        }
        let events = send(self.venue.as_mut());
        self.keep(events)
    }
}

impl TradingVenue for Guarded {
    fn submit(&mut self, intent: OrderIntent) -> Vec<VenueEvent> {
        self.enter(|venue| venue.submit(intent))
    }

    fn amend_price(&mut self, id: OrderId, price: Decimal) -> Vec<VenueEvent> {
        if let Some(refused) = self.refused() {
            return refused;
        }
        let events = self.venue.amend_price(id, price);
        self.keep(events)
    }

    fn amend_bracket(&mut self, target: BracketTarget, bracket: Bracket) -> Vec<VenueEvent> {
        if let Some(refused) = self.refused() {
            return refused;
        }
        let events = self.venue.amend_bracket(target, bracket);
        self.keep(events)
    }

    fn cancel(&mut self, id: OrderId) -> Vec<VenueEvent> {
        if let Some(refused) = self.refused() {
            return refused;
        }
        let events = self.venue.cancel(id);
        self.keep(events)
    }

    fn close(&mut self, amount: CloseAmount) -> Vec<VenueEvent> {
        if let Some(refused) = self.refused() {
            return refused;
        }
        let events = self.venue.close(amount);
        self.keep(events)
    }

    fn flatten(&mut self) -> Vec<VenueEvent> {
        if let Some(refused) = self.refused() {
            return refused;
        }
        let events = self.venue.flatten();
        self.keep(events)
    }

    /// Never held: a kill switch reaches the venue whatever the route does.
    fn halt(&mut self) -> Vec<VenueEvent> {
        let events = self.venue.halt();
        self.keep(events)
    }

    fn resume(&mut self) -> Vec<VenueEvent> {
        let events = self.venue.resume();
        self.keep(events)
    }

    fn halted(&self) -> bool {
        self.venue.halted()
    }

    fn on_trade(&mut self, trade: &Trade) -> Vec<VenueEvent> {
        let events = self.venue.on_trade(trade);
        self.keep(events)
    }

    fn seed(&mut self, trade: &Trade) {
        self.venue.seed(trade);
    }

    fn reset(&mut self) -> Vec<VenueEvent> {
        let events = self.venue.reset();
        self.keep(events)
    }

    fn mark_price(&self) -> Option<Decimal> {
        self.venue.mark_price()
    }

    fn mark_timestamp_ms(&self) -> Option<i64> {
        self.venue.mark_timestamp_ms()
    }

    fn book(&self) -> &Book {
        self.venue.book()
    }

    fn position_unknown(&self) -> bool {
        self.venue.position_unknown()
    }

    fn working_orders(&self) -> &[Order] {
        self.venue.working_orders()
    }

    fn in_flight(&self) -> usize {
        self.venue.in_flight()
    }

    fn closing(&self) -> Decimal {
        self.venue.closing()
    }

    fn in_flight_entries(&self, out: &mut Vec<OrderId>) {
        self.venue.in_flight_entries(out);
    }

    fn in_flight_entry(&self, id: OrderId) -> Option<&Order> {
        self.venue.in_flight_entry(id)
    }
}

/// Where broker round trips are written: one file per run, under the
/// symbol's folder, named from the first close's venue time.
#[derive(Debug, Default)]
pub(crate) struct BrokerJournal {
    path: Option<PathBuf>,
    warned: bool,
    /// Every file this session has written broker closes to.
    written: Vec<PathBuf>,
}

impl PaperAccount {
    /// Route orders to `venue`, the broker the trader armed. It trades the
    /// account's symbol from now on; nothing it already holds is touched.
    pub fn attach_broker(&mut self, mut venue: Box<dyn BrokerVenue>) {
        let events = if self.symbol.is_empty() {
            Vec::new()
        } else {
            venue.set_symbol(&self.symbol)
        };
        self.venue.broker = Some(Guarded {
            reads: venue.state_reads(),
            kind: (venue.account()).map(|facts| crate::route::of_mode(facts.trade_mode)),
            venue,
            routed: true,
            held: false,
            entries_wait: false,
            exposed: BTreeSet::new(),
            unread_open: None,
            doubt: false,
            let_go: false,
            for_route: Vec::new(),
            reducing: Reducing::default(),
        });
        self.recount_lock_close();
        self.handle_events(events);
        let _ = self.told_lock();
    }

    /// Route orders back to the simulator, keeping the broker venue in view
    /// while it holds anything.
    pub fn park_broker(&mut self) {
        if let Some(broker) = self.venue.broker.as_mut() {
            broker.routed = false;
        }
        let _ = self.told_lock();
    }

    /// Latch the kill switch on every venue this account holds.
    pub fn halt_all(&mut self) {
        let events = self.venue.kill();
        self.handle_events(events);
    }

    /// Ask the broker venue, if it is here, to clear its kill switch. Answers
    /// whether it refused (its link is down). The simulator stays latched.
    pub(crate) fn clear_broker_halt(&mut self) -> bool {
        let shown = self.venue.broker_shown();
        let events = (self.venue.broker.as_mut()).map_or_else(Vec::new, TradingVenue::resume);
        let refused = (events.iter()).any(|event| matches!(event, VenueEvent::Rejected(_)));
        if shown {
            self.handle_events(events);
        }
        refused
    }

    /// Clear the simulator's kill switch alone.
    pub(crate) fn clear_sim_halt(&mut self) {
        let events = self.venue.sim.resume();
        if !self.venue.broker_shown() {
            self.handle_events(events);
        }
    }

    /// Latch the simulator alone: on a broker, a halt is a press.
    pub(crate) fn halt_sim(&mut self) {
        let events = self.venue.sim.halt();
        if !self.venue.broker_shown() {
            self.handle_events(events);
        }
    }

    /// Whether the simulator's kill switch is latched, shown or not.
    #[must_use]
    pub fn sim_halted(&self) -> bool {
        self.venue.sim.halted()
    }

    /// Whether the simulator has nothing open, shown or not.
    pub(crate) fn sim_idle(&self) -> bool {
        self.venue.sim.is_idle()
    }

    /// Whether the kill switch is latched on the venue orders go to.
    #[must_use]
    pub fn halted(&self) -> bool {
        self.venue.halted()
    }

    /// Refuse every new entry with `standby` while a broker route is armed on
    /// another chart.
    pub fn stand_by(&mut self, standby: Option<&'static str>) {
        self.venue.standby = standby;
    }

    /// Whether the venue this chart waits for reads another's result.
    pub(crate) fn wait_for_read(&mut self, reading: bool) {
        self.venue.reading = reading;
    }

    /// The refusal of anything but an entry while the venue is away or not
    /// read, said on the chart; `None` when a press may go on. Asked before
    /// what is open is read: nothing is to be seen then, and a press on nothing
    /// is silent.
    pub fn nothing_goes_out(&mut self) -> Option<Vec<VenueEvent>> {
        let events = standby_refusal(self.venue.waits()?);
        self.handle_events(events.clone());
        Some(events)
    }

    /// Whether an exit was pressed here while the venue was away, once.
    pub(crate) fn take_exit_asked(&mut self) -> bool {
        std::mem::take(&mut self.venue.exit_asked)
    }

    /// The logins the attached broker may have something open on, for the
    /// next account that takes it ([`Self::expect_open`]). Let go, none.
    pub(crate) fn broker_open_on(&self) -> BTreeSet<AccountKey> {
        let broker = self.venue.broker.as_ref().filter(|broker| !broker.let_go);
        broker.map_or_else(BTreeSet::new, |broker| broker.exposed.clone())
    }

    /// The venue just attached came from an account with these open: this one
    /// is not flat until it is read.
    pub(crate) fn expect_open(&mut self, open: BTreeSet<AccountKey>) {
        if let Some(broker) = self.venue.broker.as_mut() {
            broker.exposed = open;
        }
    }

    /// Whether the attached broker has a position or an order open, or may
    /// have as last read, or a close whose result is not read.
    #[must_use]
    pub fn broker_exposed(&self) -> bool {
        (self.venue.broker.as_ref()).is_some_and(|broker| {
            broker.exposed() || broker.venue.readout(&self.symbol).exit_unread.may_be()
        })
    }

    /// Whether the attached broker still has the result of a close here to
    /// read, and the trader has not let it go.
    pub(crate) fn exit_unread(&self) -> bool {
        (self.venue.broker.as_ref()).is_some_and(|broker| {
            !broker.let_go && broker.venue.readout(&self.symbol).exit_unread.may_be()
        })
    }

    /// The venue, now on another asset, knows of a result here not read yet
    /// (or has read it).
    pub(crate) fn mark_unread(&mut self, unread: bool) {
        self.venue.unread = unread;
    }

    /// Whether a result here waits for the venue to come back.
    pub(crate) fn left_unread(&self) -> bool {
        self.venue.unread
    }

    /// Hold entries on the attached venue while another chart's result waits.
    pub(crate) fn hold_entries(&mut self, wait: bool) {
        if let Some(broker) = self.venue.broker.as_mut() {
            broker.entries_wait = wait;
        }
    }

    /// Whether the broker venue must stay here rather than serve a chart on
    /// `symbol`: something is open on this asset and the trader has not let
    /// it go. The same asset, or one known to have own exposure to close or a
    /// result to read, may have it.
    #[must_use]
    pub fn keeps_broker_from(&self, symbol: &str) -> bool {
        let Some(broker) = self.venue.broker.as_ref() else {
            return false;
        };
        if broker.let_go || !self.broker_exposed() || symbol == self.symbol {
            return false;
        }
        let there = broker.venue.readout(symbol);
        !(there.own_open.surely() || there.exit_unread.surely())
    }

    /// Why the tab may not close or leave its asset now, if it may not: the
    /// broker venue would lose sight of what is open there. An order in doubt
    /// is known to the venue alone, so it keeps the tab after Simulated too;
    /// with nothing open there the venue goes back to the desk, doubt and all.
    #[must_use]
    pub fn leave_block(&self) -> Option<String> {
        let symbol = &self.symbol;
        let Some(broker) = self.venue.broker.as_ref() else {
            return self.venue.unread.then(|| {
                format!("{symbol} has a result not read yet: show its chart or press Simulated")
            });
        };
        if broker.let_go || !self.broker_exposed() {
            let on = broker.venue.doubt_on()?;
            let way = if broker.routed {
                " or go back to Simulated"
            } else {
                ""
            };
            return Some(format!(
                "{on} has an order that may be live: check the terminal and acknowledge it in the Trading panel of its chart{way}"
            ));
        }
        let (open, wait) = if broker.venue.position().is_some() {
            ("has an open position", "close it first")
        } else if broker.venue.position_unknown()
            || (broker.venue.is_idle() && !broker.exposed.is_empty())
        {
            ("may have an open position", "close it first")
        } else if broker.venue.is_idle() {
            ("has a result not read yet", "wait for it")
        } else {
            ("has an open order", "close it first")
        };
        // Disarmed on its own, the route is on Simulated already.
        let way = if broker.routed {
            "go back to Simulated"
        } else {
            "press Simulated again"
        };
        Some(format!("{symbol} {open}: {wait} or {way}"))
    }

    /// The trader went back to the simulator by hand: the tab is free,
    /// whatever is open or cannot be read. Answers what to tell them, once.
    pub fn let_broker_go(&mut self) -> Option<String> {
        let exposed = self.broker_exposed();
        let left = std::mem::take(&mut self.venue.unread);
        let told = match self.venue.broker.as_mut().filter(|_| exposed) {
            Some(broker) => std::mem::replace(&mut broker.let_go, true),
            None => !left,
        };
        let symbol = &self.symbol;
        (!told).then(|| {
            format!(
                "Simulated: {symbol} may still be open at the broker - check it in the terminal"
            )
        })
    }

    /// Refuse every write to the attached broker venue while `held` (reconnecting).
    pub fn hold_broker(&mut self, held: bool) {
        if let Some(broker) = self.venue.broker.as_mut() {
            broker.held = held;
        }
    }

    /// Route orders to the attached broker venue again.
    pub fn resume_broker(&mut self) -> bool {
        let Some(broker) = self.venue.broker.as_mut() else {
            return false;
        };
        broker.routed = true;
        broker.let_go = false;
        let _ = self.told_lock();
        true
    }

    /// Hand the broker venue back, routing orders to the simulator. Every
    /// change of the venue shown re-tells the lock this account's open
    /// result, so a venue handed to another tab is never counted twice.
    pub fn detach_broker(&mut self) -> Option<Box<dyn BrokerVenue>> {
        let venue = self.venue.broker.take().map(|broker| broker.venue);
        let _ = self.told_lock();
        venue
    }

    /// The broker venue attached to this account, routed to or parked.
    #[must_use]
    pub fn broker(&self) -> Option<&dyn BrokerVenue> {
        self.venue
            .broker
            .as_ref()
            .map(|broker| broker.venue.as_ref())
    }

    /// Whose book the chart shows: the simulator's is `None`, and a broker's
    /// without an account it could read is no one's.
    pub(crate) fn shown_account(&self) -> Option<Option<AccountKey>> {
        let broker = self.broker().filter(|_| self.broker_shown())?;
        Some(broker.account().map(AccountKey::of))
    }

    /// Closes on their way at the venue shown, an exit that waits included.
    #[must_use]
    pub fn closes_in_flight(&self) -> usize {
        match self.broker() {
            Some(broker) if self.venue.broker_shown() => broker.closes_in_flight(),
            _ => {
                let mut entries = Vec::new();
                self.venue.in_flight_entries(&mut entries);
                self.venue.in_flight().saturating_sub(entries.len())
            }
        }
    }

    pub(super) fn venue_broker_mut(&mut self) -> Option<&mut (dyn BrokerVenue + 'static)> {
        self.venue
            .broker
            .as_mut()
            .map(|broker| broker.venue.as_mut())
    }

    /// The number a plate wears for `owner`: the broker's ticket while the
    /// venue is shown and has one, else `None` (the account's own `#n`).
    #[must_use]
    pub fn venue_ref(&self, owner: quantick_trading::BracketTarget) -> Option<u64> {
        let broker = self.broker().filter(|_| self.broker_shown())?;
        match owner {
            quantick_trading::BracketTarget::Order(id) => broker.order_ref(id),
            quantick_trading::BracketTarget::Position => broker.position_ref(),
        }
    }

    /// The id a working order's plate shows: the broker's ticket, else the account's.
    #[must_use]
    pub fn plate_id(&self, id: OrderId) -> u64 {
        self.venue_ref(quantick_trading::BracketTarget::Order(id))
            .unwrap_or(id.0)
    }

    /// Whether a working order's plate is drawn provisional: sent to the
    /// broker, not yet confirmed as it stands.
    #[must_use]
    pub fn awaiting_ack(&self, id: OrderId) -> bool {
        self.broker_shown()
            && self
                .broker()
                .is_some_and(|broker| !broker.is_acknowledged(id))
    }

    /// The price a change on its way asks of the broker for order `id`: for drawing
    /// alone. Lock, risk and position read the price the venue shows.
    #[must_use]
    pub fn wanted_price(&self, id: OrderId) -> Option<Decimal> {
        let broker = self.broker().filter(|_| self.broker_shown())?;
        broker.wanted_price(id)
    }

    /// The same for the stop and the target of the position.
    #[must_use]
    pub fn wanted_levels(&self) -> quantick_trading::Bracket {
        let broker = self.broker().filter(|_| self.broker_shown());
        broker.map_or_else(quantick_trading::Bracket::none, |broker| {
            broker.wanted_levels()
        })
    }

    /// Whether orders go to the broker venue.
    #[must_use]
    pub fn broker_routed(&self) -> bool {
        self.venue
            .broker
            .as_ref()
            .is_some_and(|broker| broker.routed)
    }

    /// Whether the broker venue is the one on the chart: routed, or parked
    /// with a position or orders still open there.
    #[must_use]
    pub fn broker_shown(&self) -> bool {
        self.venue.broker_shown()
    }

    /// A parked broker venue that still holds a position or orders: its
    /// plates stay on the chart, read-only.
    #[must_use]
    pub fn parked_broker(&self) -> Option<&dyn BrokerVenue> {
        if self.broker_routed() {
            return None;
        }
        self.broker().filter(|broker| !broker.is_idle())
    }

    /// Whose orders the account shows and labels now: the simulator, or the
    /// shown broker venue in its own word for the account.
    #[must_use]
    pub fn route_kind(&self) -> Route {
        if !self.broker_shown() {
            return Route::Sim;
        }
        (self.broker().and_then(BrokerVenue::account))
            .map(|facts| crate::route::of_mode(facts.trade_mode))
            .or(self.venue.broker.as_ref().and_then(|broker| broker.kind))
            .unwrap_or(Route::Real)
    }

    /// Why an entry is refused now on the broker shown, if one is (parked exposure
    /// or the routed venue's block); the toolbar and the ticket read this one answer.
    #[must_use]
    pub fn entry_block(&self) -> Option<&'static str> {
        if let Some(why) = self.venue.standing_by() {
            return Some(why);
        }
        let broker = self.broker()?;
        if self.venue.broker.as_ref().is_some_and(|broker| broker.held) {
            return Some(RECONNECTING_BLOCK);
        }
        if !self.broker_routed() {
            return self.broker_shown().then_some(PARKED_ENTRY_BLOCK);
        }
        if (self.venue.broker.as_ref()).is_some_and(|broker| broker.entries_wait) {
            return Some(UNREAD_ENTRY_BLOCK);
        }
        broker.entry_block()
    }

    /// Whether an entry button may be pressed: a price and no broker block.
    #[must_use]
    pub fn entry_ready(&self) -> bool {
        self.ready() && self.entry_block().is_none()
    }

    /// Whether what the broker shows is only what was read last: its link is
    /// up, but its account is not read, or not again since it was away.
    pub(super) fn last_read(&self) -> bool {
        let old =
            |broker: &dyn BrokerVenue| broker.link_state() == LinkState::Up && !broker.is_read();
        self.broker_shown() && self.broker().is_some_and(old)
    }

    /// The chip every position surface leads with, in the route's word:
    /// `SIM LONG 2`, `REAL SHORT 1`, `REAL SHORT 1 (last read)`, `REAL
    /// POSITION UNKNOWN`; `None` while flat.
    #[must_use]
    pub fn position_chip(&self) -> Option<String> {
        if self.venue().position_unknown() {
            return Some(format!("{} POSITION UNKNOWN", self.route_kind().word()));
        }
        let position = self.venue().position()?;
        let side = crate::format::position_word(position.side);
        let quantity = crate::format::fmt_decimal(position.quantity);
        let old = if self.last_read() { " (last read)" } else { "" };
        Some(format!(
            "{} {side} {quantity}{old}",
            self.route_kind().word()
        ))
    }

    /// The position's words on the chart: its chip, and the average entry when
    /// the axis does not write it: it stands between two ticks
    /// (`SIM LONG 2 @ 167612.5`), or the axis writes no prices (not `on_axis`).
    #[must_use]
    pub fn position_tag(&self, on_axis: bool) -> Option<String> {
        let chip = self.position_chip()?;
        let price = self.venue().position()?.avg_price;
        let average = self.prices().average(price);
        Some(if on_axis && average == self.prices().axis(price) {
            chip
        } else {
            format!("{chip} @ {average}")
        })
    }

    /// The tone the chart's broker marks wear: the route's colour while a
    /// broker venue is shown, lost while its link is down or no account can
    /// be read.
    #[must_use]
    pub fn route_tone(&self) -> crate::route::RouteTone {
        use crate::route::RouteTone;
        match (
            self.route_kind(),
            self.broker().is_none_or(|broker| {
                broker.link_state() == LinkState::Lost || broker.account().is_none()
            }),
        ) {
            (Route::Sim, _) => RouteTone::Sim,
            (_, true) => RouteTone::Lost,
            (Route::Demo, _) => RouteTone::Demo,
            (Route::Real, _) => RouteTone::Real,
        }
    }

    /// Hand the attached broker the time before waiting prints drain: one of
    /// them may order a flatten, which must not leave already expired.
    pub fn tell_broker_time(&mut self, now_ms: i64) {
        self.asked.now_ms = now_ms;
        if let Some(guarded) = self.venue.broker.as_mut() {
            guarded.venue.clock(now_ms);
        }
    }

    /// Drain the attached broker, routed or parked, hand it `now_ms` (a silent link
    /// is declared lost there), and return its notices for the route.
    pub fn poll_broker(&mut self, now_ms: i64) -> Vec<VenueNotice> {
        let route = self.route_kind();
        let Some(guarded) = self.venue.broker.as_mut() else {
            return Vec::new();
        };
        // What another drain took off first, in the order it was said.
        let mut notices = std::mem::take(&mut guarded.for_route);
        let broker = guarded.venue.as_mut();
        let mut events = broker.poll();
        events.extend(broker.tick(now_ms));
        notices.extend(notices_of(&events));
        self.asked.tick(now_ms, &notices);
        guarded.note_open(&events);
        guarded.note_read();
        if route.is_broker() {
            self.handle_events_from(events, route);
        } else {
            // Parked: closes still go to the broker's journal and refusals and
            // notices to the log; nothing may reach the simulator's bot buffer.
            for event in events {
                super::broker_log::log_broker_event(&event, "parked", &self.symbol);
                self.note_broker(&event);
                self.note_reduction(&event);
                if let VenueEvent::Notice(notice) = &event {
                    self.note_unsent_exit(notice, route);
                }
                if let VenueEvent::Closed {
                    trade,
                    broker_account: Some(mode),
                } = event
                {
                    self.count_close(&trade, Some(mode));
                    self.journal_broker(&trade, mode);
                    self.outbox.journal_changed = true;
                }
            }
        }
        self.watch_lock();
        self.watch_reductions();
        self.check_lock_close(now_ms);
        self.say_left_open();
        notices
    }

    /// The folder broker round trips go to: `real-trades` beside the paper one.
    #[must_use]
    pub fn broker_trades_dir(&self) -> PathBuf {
        crate::report::journals::broker_dir(&self.dir)
    }

    /// Every file this session has written broker closes to: those trades
    /// are this session's, though only their journal holds them.
    #[must_use]
    pub fn session_broker_journal_paths(&self) -> &[PathBuf] {
        &self.broker_journal.written
    }

    pub fn journal_paths(&self) -> impl Iterator<Item = &PathBuf> {
        self.session_journal_paths()
            .iter()
            .chain(self.broker_journal.path.iter())
    }

    /// Price the simulator's fills with `costs` from the next print on (free where
    /// the host declares none); a broker route charges its own fees.
    pub fn set_fill_costs(&mut self, costs: FillCosts) {
        self.venue.sim.set_fill_costs(costs);
    }

    /// Stamp the simulator's orders placed from now on, and the positions and
    /// round trips they open, with `origin`; a broker records none.
    pub fn set_origin(&mut self, origin: TradeOrigin) {
        self.asked.hand = origin.clone();
        self.venue.sim.set_origin(origin);
    }

    /// The in-memory ledger tail is always the simulator's. Broker rows are read
    /// from their journal so switching routes cannot relabel or duplicate them.
    pub fn simulator_trades(&self) -> &[ClosedTrade] {
        self.venue.sim.closed_trades()
    }

    pub fn execution_source(&self) -> history::SessionSource {
        if self.broker_shown() {
            history::SessionSource::Broker(
                self.broker()
                    .and_then(BrokerVenue::account)
                    .map_or(TradeMode::Unknown, |facts| facts.trade_mode),
            )
        } else {
            self.session_source()
        }
    }

    /// Append one broker round trip to its own journal; returns whether it landed.
    pub(super) fn journal_broker(&mut self, trade: &ClosedTrade, mode: TradeMode) -> bool {
        let rows = history::write_account(mode).to_owned() + &history::write_trade(trade);
        self.append_broker(trade.closed_ms, &rows)
    }

    /// The trader asks the broker venue to set the stop and target again. What
    /// it answers is said here, and a refusal is returned too.
    pub(crate) fn protect_again(&mut self) -> Option<String> {
        let events = self.venue_broker_mut()?.protect_again();
        let refused = events.iter().find_map(|event| match event {
            VenueEvent::Rejected(reason) => Some(reason.to_string()),
            _ => None,
        });
        self.handle_events(events);
        refused
    }

    /// The trader's ack of what `revision` showed, at the told `now_ms`. An
    /// order in doubt is cleared whatever the market, the link or the disk do;
    /// the answer is what is then still to be said. A mismatch is acknowledged
    /// only once journaled ([`Self::ack_mismatches`]).
    pub fn ack_reconcile(
        &mut self,
        revision: u64,
        now_ms: i64,
    ) -> Result<Option<String>, &'static str> {
        let venue = self.broker().ok_or("no broker venue on this chart")?;
        let (report, stamp_ms) = (venue.reconcile(), venue.mark_timestamp_ms());
        let rows = journal_rows(DOUBT_ACKED, report.unacked().filter(|m| m.is_doubt()));
        if rows.is_empty() {
            return self.ack_mismatches(revision).map(|()| None);
        }
        (self.venue_broker_mut()).map_or(Ok(()), |venue| venue.ack_doubts(revision))?;
        let mut said = Vec::new();
        if !self.append_broker(stamp_ms.unwrap_or(now_ms), &rows) {
            said.push("not recorded, the journal could not be written".to_owned());
        }
        if report.unacked().any(|m| !m.is_doubt())
            && let Err(why) = self.ack_mismatches(revision)
        {
            said.push(format!("the mismatch still waits: {why}"));
        }
        let cleared = |said: String| format!("order in doubt cleared - {said}");
        Ok((!said.is_empty()).then(|| cleared(said.join("; "))))
    }

    /// The mismatches alone, journaled first as comment rows.
    fn ack_mismatches(&mut self, revision: u64) -> Result<(), &'static str> {
        let venue = self.broker().ok_or("no broker venue on this chart")?;
        let (report, stamp_ms) = (venue.reconcile(), venue.mark_timestamp_ms());
        report.ack_block(revision).map_or(Ok(()), Err)?;
        let (exits, rest): (Vec<_>, Vec<_>) =
            (report.unacked().filter(|m| !m.is_doubt())).partition(|m| m.is_unsent());
        let rows =
            journal_rows(ADJUSTED, rest.into_iter()) + &journal_rows(EXIT_ENDED, exits.into_iter());
        let stamp_ms = stamp_ms.ok_or("no broker time yet to name the journal by")?;
        if !rows.is_empty() && !self.append_broker(stamp_ms, &rows) {
            return Err("the adjustment could not be journaled - nothing was acknowledged");
        }
        (self.venue_broker_mut()).map_or(Ok(()), |venue| venue.ack_reconcile(revision))
    }

    /// An unattributed broker close: a journal comment row and its points on the day's loss.
    pub(super) fn note_broker(&mut self, event: &VenueEvent) {
        let VenueEvent::Notice(notice @ VenueNotice::UnattributedClose { pnl_points, .. }) = event
        else {
            return;
        };
        let facts = self.broker().and_then(BrokerVenue::account);
        let route = facts.map_or(Route::Real, |f| crate::route::of_mode(f.trade_mode));
        let stamp = self.broker().and_then(TradingVenue::mark_timestamp_ms);
        if let (Some(points), Some(lock)) = (pnl_points, self.lock_on(route)) {
            let asset = self.lock_at().asset;
            lock.record_unattributed(crate::trading_lock::RouteAsset { route, asset }, *points);
        }
        let _ = stamp.is_some_and(|ms| self.append_broker(ms, &format!("# {notice}\n")));
    }

    /// Append `rows` to the broker journal, a new file named from `stamp_ms`.
    pub(super) fn append_broker(&mut self, stamp_ms: i64, rows: &str) -> bool {
        if self.symbol.is_empty() {
            return false;
        }
        let folder = self.broker_trades_dir().join(sanitize_symbol(&self.symbol));
        if self
            .broker_journal
            .path
            .as_ref()
            .is_some_and(|path| path.parent() != Some(folder.as_path()))
        {
            self.broker_journal.path = None;
            self.broker_journal.warned = false;
        }
        let path = self.broker_journal.path.get_or_insert_with(|| {
            folder.join(format!(
                "{}.{}",
                super::utc_compact(stamp_ms),
                history::FILE_EXTENSION
            ))
        });
        if self.broker_journal.written.last() != Some(&*path) {
            self.broker_journal.written.push(path.clone());
        }
        let mut text = String::new();
        if !path.exists() {
            text.push_str(&history::write_header(
                &self.symbol,
                history::SessionSource::Broker(TradeMode::Unknown),
            ));
        }
        text.push_str(rows);
        let written = std::fs::create_dir_all(&folder).and_then(|()| {
            use std::io::Write;
            std::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(&*path)
                .and_then(|mut file| file.write_all(text.as_bytes()))
        });
        if let Err(error) = &written
            && !self.broker_journal.warned
        {
            self.broker_journal.warned = true;
            tracing::warn!(
                target: "quantick::app",
                schema_version = 1_u8,
                event_code = "BROKER_TRADE_JOURNAL_FAILED",
                path = %path.display(),
                %error,
                action = "trade_not_saved",
                "could not append to the broker trade history"
            );
        }
        written.is_ok()
    }
}

fn notices_of(events: &[VenueEvent]) -> Vec<VenueNotice> {
    events
        .iter()
        .filter_map(|event| match event {
            VenueEvent::Notice(notice) => Some(notice.clone()),
            _ => None,
        })
        .collect()
}

/// One comment row per acknowledged line, each led by `lead`.
fn journal_rows<'a>(lead: &str, acked: impl Iterator<Item = &'a Mismatch>) -> String {
    acked
        .map(|m| lead.to_owned() + &serde_json::to_string(m).unwrap_or_default() + "\n")
        .collect()
}

const DOUBT_ACKED: &str = "# order with no clear answer acknowledged, outcome not known here: ";
const EXIT_ENDED: &str = "# exit not carried out, acknowledged: ";
const ADJUSTED: &str =
    "# unattributed broker adjustment acknowledged, P&L unknown without a price, quantity only: ";
