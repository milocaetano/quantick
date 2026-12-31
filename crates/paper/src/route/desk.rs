//! The one broker venue and the account it routes through.
//!
//! A terminal is logged into one account, so there is one broker venue per
//! run, unattached or inside the account of the chart it routes for.
//! [`BrokerDesk`] follows the active chart while armed and parks it while
//! exposure stays open. It never leaves an asset with something open there
//! for a chart of another ([`PaperAccount::keeps_broker_from`]): that chart's
//! entries stand by. A chart with something of its own to close gets it, after
//! [`EXIT_READ_MS`] at most if a close is still unread where it is; the venue
//! then goes back for that result, as long at most, once it filled. An exit
//! pressed meanwhile is refused aloud and ends the wait at once.
//!
//! A chart that cannot route never takes it: the route stays armed in its
//! home account and that chart's entries stand by. The home chart itself
//! ceasing to route disarms. Tabs come as an [`AccountsPort`]; nothing reads a clock.

use quantick_trading::broker::{ChartRoute, FEED_CANNOT_ROUTE};
use quantick_trading::reconcile::Mismatch;
use quantick_trading::{BrokerConnector, BrokerVenue, LinkState, VenueEvent, VenueNotice};

use super::{
    AccountKey, AccountRoute, Actor, HELD_ENTRY_BLOCK, Leave, Refusal, Route, RouteChange,
    RouteFacts, RouteRequest, STANDBY_ENTRY_BLOCK,
};
use crate::PaperAccount;

/// How long at most a chart with something of its own to close waits while the
/// venue reads the result of a close on another.
pub const EXIT_READ_MS: i64 = 1_000;

/// How long the venue stays at least before it goes back for another result:
/// a close filled in parts must not take it away for each.
const BETWEEN_READS_MS: i64 = 5_000;

/// An order in doubt was cleared with no account to journal it.
const NOT_RECORDED: &str = "order in doubt cleared - not recorded, no chart holds the broker now";

/// The same for the exits not carried out.
const EXIT_NOT_RECORDED: &str =
    "exit not carried out acknowledged - not recorded, no chart holds the broker now";

/// The same for both at once.
const BOTH_NOT_RECORDED: &str = "order in doubt cleared and exit not carried out acknowledged - not recorded, no chart holds the broker now";

/// The host's tabs, as the desk reaches them: which one is active, and each
/// one's account by a key the host keeps stable for the tab's life.
pub trait AccountsPort {
    /// The key of the tab whose chart is active.
    fn active_tab(&self) -> u64;
    /// The account of the tab under `key`, while it is open.
    fn account(&self, key: u64) -> Option<&PaperAccount>;
    /// The same, to act on.
    fn account_mut(&mut self, key: u64) -> Option<&mut PaperAccount>;
    /// The key of every open tab.
    fn tabs(&self) -> Vec<u64>;
}

/// What the trader did to the route block in the Trading panel or the
/// toolbar notice; the desk decides what it means.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RoutePress {
    /// Open or close the account list.
    ToggleList,
    /// Open the account list (the toolbar notice).
    OpenList,
    /// A one-click row.
    Click(Route),
    /// The REAL row is pressed.
    HoldStart,
    /// The REAL row was painted this frame and is still pressed; a frame without
    /// it ends the hold (an unpainted row cannot report a release).
    HoldStill,
    /// The REAL row is let go.
    HoldRelease,
    /// The choice asked for when leaving with exposure; `None` stays.
    Leave(Option<Leave>),
    /// Acknowledge the broker's mismatches the sheet showed at this revision.
    AckReconcile(u64),
    /// The kill switch's row has the button down on it; `fresh` when it went
    /// down there in this very frame. The session's own, never the desk's.
    HoldToClear { fresh: bool },
    /// Set the wanted stop and target again: the window sends its named call,
    /// never this press to the session.
    ProtectAgain,
    /// The other granted venue's row. The session's own, never the desk's.
    SwitchBroker,
}

/// What the host knows about the active chart and the config.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct SourceFacts {
    /// A venue under `[broker]` is enabled.
    pub broker_enabled: bool,
    /// The active chart's `FeedCapabilities::order_routing`, or the host's word
    /// for a plugin venue's symbol map.
    pub source_routes: bool,
    /// The active chart plays a recording.
    pub replay: bool,
}

/// A connector for a host with no broker: builds nothing.
struct NoBroker;

impl BrokerConnector for NoBroker {
    fn connect(&mut self, _symbol: &str) -> Option<Box<dyn BrokerVenue>> {
        None
    }
}

/// The route, the broker venue and where it sits.
pub struct BrokerDesk {
    route: AccountRoute,
    /// Built and attached to no account.
    loose: Option<Box<dyn BrokerVenue>>,
    /// The tab whose account holds it.
    home: Option<u64>,
    /// The tab whose entries stand by while the route waits away from it.
    standby: Option<u64>,
    /// Since when the venue reads a result away from the active chart, and
    /// whether that chart still waits for it.
    reading: Option<i64>,
    reads_on: bool,
    /// When the venue last went back for a result, and whether it is there.
    visited: Option<i64>,
    visiting: bool,
    /// The account list is open in the Trading panel.
    pub sheet_open: bool,
    /// A disarm or refusal the trader has not been told about yet.
    toast: Option<String>,
    /// The positions no lock sees any more.
    unwatched: super::unwatched::Unwatched,
    /// The held row reported itself still pressed since the last frame.
    hold_seen: bool,
    /// What builds the venue, names it and judges which charts it takes.
    pub(super) connector: Box<dyn BrokerConnector>,
}

impl Default for BrokerDesk {
    fn default() -> Self {
        Self::through(Box::new(NoBroker))
    }
}

impl BrokerDesk {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// A desk whose venue is `connector`'s.
    #[must_use]
    pub fn through(connector: Box<dyn BrokerConnector>) -> Self {
        Self {
            route: AccountRoute::new(),
            loose: None,
            home: None,
            standby: None,
            reading: None,
            reads_on: false,
            visited: None,
            visiting: false,
            sheet_open: false,
            toast: None,
            unwatched: super::unwatched::Unwatched::default(),
            hold_seen: false,
            connector,
        }
    }

    #[must_use]
    pub fn route(&self) -> &AccountRoute {
        &self.route
    }

    /// Whether a broker venue has been built this run.
    #[must_use]
    pub fn has_venue(&self) -> bool {
        self.loose.is_some() || self.home.is_some()
    }

    /// Hand over the venue the host built. Ignored when one exists: there is
    /// one terminal, so there is one venue.
    pub fn install(&mut self, venue: Box<dyn BrokerVenue>) {
        if !self.has_venue() {
            self.loose = Some(venue);
        }
    }

    /// Drop the venue no chart holds, as the broker is changed.
    pub(super) fn discard_venue(&mut self) {
        self.loose = None;
    }

    /// The venue while it is attached to no account.
    pub(super) fn loose_venue(&self) -> Option<&dyn BrokerVenue> {
        self.loose.as_deref()
    }

    /// The broker venue, wherever it sits.
    #[must_use]
    pub fn venue<'a>(&'a self, port: &'a dyn AccountsPort) -> Option<&'a dyn BrokerVenue> {
        if let Some(loose) = self.loose_venue() {
            return Some(loose);
        }
        port.account(self.home?)?.broker()
    }

    /// Latch every venue that can hold exposure: each tab's simulator and the
    /// broker venue wherever it sits, attached or not.
    pub fn kill(&mut self, port: &mut dyn AccountsPort) {
        for key in port.tabs() {
            if let Some(account) = port.account_mut(key) {
                account.halt_all();
            }
        }
        if let Some(loose) = self.loose.as_mut() {
            let _ = loose.halt();
        }
    }

    /// Ask the broker venue, wherever it sits, to clear its latch. Answers
    /// whether it refused.
    pub(super) fn clear_broker(&mut self, port: &mut dyn AccountsPort) -> bool {
        if let Some(loose) = self.loose.as_mut() {
            return (loose.resume().iter()).any(|event| matches!(event, VenueEvent::Rejected(_)));
        }
        let home = self.home.and_then(|home| port.account_mut(home));
        home.is_some_and(PaperAccount::clear_broker_halt)
    }

    /// Why the venue takes no orders from the active chart, if it takes none.
    fn route_block(&self, port: &dyn AccountsPort, source: SourceFacts) -> Option<&'static str> {
        if self.stays_home(port) {
            return Some(HELD_ENTRY_BLOCK);
        }
        let chart = port.account(port.active_tab());
        self.connector.route_block(ChartRoute {
            symbol: chart.map_or("", PaperAccount::symbol),
            feed_routes: source.source_routes,
            replay: source.replay,
        })
    }

    /// Whether the venue stays with what is open or still unread on its home
    /// chart's asset, the active chart showing another.
    fn stays_home(&self, port: &dyn AccountsPort) -> bool {
        let active = port.active_tab();
        self.home != Some(active)
            && (self.home_account(port).zip(port.account(active))).is_some_and(|(home, active)| {
                (self.reads_on && home.symbol() != active.symbol())
                    || home.keeps_broker_from(active.symbol())
            })
    }

    /// `refusal` in the venue's own words, where it has its own for this chart.
    pub(super) fn in_venue_words(
        &self,
        port: &dyn AccountsPort,
        source: SourceFacts,
        refusal: Refusal,
    ) -> Refusal {
        match self.route_block(port, source) {
            Some(sentence)
                if refusal == Refusal::SourceCannotRoute && sentence != FEED_CANNOT_ROUTE =>
            {
                Refusal::VenueCannotRoute(sentence)
            }
            _ => refusal,
        }
    }

    /// The route's facts: config, the venue's word on the chart, and the broker's own report.
    #[must_use]
    pub fn facts(&self, port: &dyn AccountsPort, source: SourceFacts) -> RouteFacts {
        let venue = self.venue(port);
        let account = venue
            .and_then(BrokerVenue::account)
            .filter(|facts| facts.margin_mode.nets());
        RouteFacts {
            broker_enabled: source.broker_enabled,
            source_routes: self.route_block(port, source).is_none(),
            account: account.map(|facts| crate::route::of_mode(facts.trade_mode)),
            account_key: account.map(AccountKey::of),
            link_up: venue.is_some_and(|venue| venue.link_state() == LinkState::Up),
            exposure: venue.is_some_and(|venue| !venue.is_idle()),
        }
    }

    /// One frame: drain the broker, let the route react to what it said and
    /// to the facts, and put the venue where the route wants it.
    pub fn frame(&mut self, port: &mut dyn AccountsPort, source: SourceFacts, now_ms: i64) {
        let before = self.route.last_disarm();
        let was = self.route.route();
        let was_reconnecting = self.route.reconnecting_since().is_some();
        // A held REAL row arms when its hold completes, if still reported pressed.
        if self.route.hold_progress(now_ms).is_some() {
            if std::mem::take(&mut self.hold_seen) {
                self.hold_still(port, source, now_ms);
            } else {
                self.route.hold_cancel();
            }
        }
        for notice in self.poll(port, now_ms) {
            let change = self.route.on_notice(&notice, now_ms);
            self.apply(port, change);
        }
        // Before the venue moves: a close read just now is a known one.
        self.watch(port);
        self.read_results(port, now_ms);
        let facts = self.facts(port, source);
        let change = self.route.observe(&facts, now_ms);
        self.apply(port, change);
        if self.home == Some(port.active_tab()) {
            let change = self.route.home_stopped_routing(now_ms);
            self.apply(port, change);
        }
        self.place(port);
        self.watch(port);
        let active = port.active_tab();
        if let Some(account) = port.account_mut(active)
            && let Some(notice) = self.unwatched.news()
        {
            account.say_unwatched(notice);
        }
        if let Some((reason, _)) = self.route.last_disarm()
            && self.route.last_disarm() != before
        {
            let block = self.route_block(port, source);
            self.toast = Some(super::sheet::disarm_toast(was, reason, block));
        }
        let reconnecting = self.route.reconnecting_since().is_some();
        if self.route.route().is_broker() && reconnecting != was_reconnecting {
            self.toast = Some(super::sheet::reconnect_toast(
                was,
                reconnecting,
                facts.link_up,
            ));
        }
        if let Some(left) = self.unwatched.take_toast() {
            self.toast = Some(match self.toast.take() {
                Some(why) => format!("{why}. {left}"),
                None => left,
            });
        }
    }

    fn watch(&mut self, port: &dyn AccountsPort) {
        // A visit for a close's result ends by itself: nothing to say of it.
        if self.visiting && self.reads_on {
            return;
        }
        let home = self.home.and_then(|home| port.account(home));
        self.unwatched.observe(home, self.loose.is_some());
    }

    /// A named or clicked request for `route`.
    ///
    /// # Errors
    ///
    /// The route's refusal, also left as the toast for a trader's request.
    pub fn request(
        &mut self,
        port: &mut dyn AccountsPort,
        source: SourceFacts,
        request: RouteRequest,
    ) -> Result<(), Refusal> {
        let RouteRequest {
            route,
            actor,
            leave,
        } = request;
        let facts = self.facts(port, source);
        let change = (self.route.request(route, actor, &facts, leave))
            .map_err(|refusal| self.in_venue_words(port, source, refusal))?;
        self.apply(port, change);
        // A flatten on its way still holds the tab; a second press frees it.
        if (route, actor) == (Route::Sim, Actor::Trader) && leave != Some(Leave::FlattenFirst) {
            let tabs = port.tabs().into_iter();
            let mut open = tabs.filter_map(|tab| port.account_mut(tab)?.let_broker_go());
            self.toast = open.next().or(self.toast.take());
            open.for_each(drop);
        }
        self.place(port);
        Ok(())
    }

    /// The press on the REAL row begins.
    ///
    /// # Errors
    ///
    /// Why REAL cannot be armed now.
    pub fn hold_start(
        &mut self,
        port: &dyn AccountsPort,
        source: SourceFacts,
        now_ms: i64,
    ) -> Result<(), Refusal> {
        let facts = self.facts(port, source);
        (self.route.hold_start(now_ms, &facts))
            .map_err(|refusal| self.in_venue_words(port, source, refusal))?;
        self.hold_seen = true;
        Ok(())
    }

    /// The REAL row is still held: arms once the hold has lasted.
    pub fn hold_still(&mut self, port: &mut dyn AccountsPort, source: SourceFacts, now_ms: i64) {
        let facts = self.facts(port, source);
        let change = self.route.hold_update(now_ms, &facts);
        self.held(port, change);
    }

    /// The REAL row is let go: arms only if the hold had lasted.
    pub fn hold_release(&mut self, port: &mut dyn AccountsPort, source: SourceFacts, now_ms: i64) {
        let facts = self.facts(port, source);
        let change = self.route.hold_release(now_ms, &facts);
        self.held(port, change);
    }

    /// Carry out what a hold decided; an arm closes the list.
    fn held(&mut self, port: &mut dyn AccountsPort, change: RouteChange) {
        if change != RouteChange::None {
            self.sheet_open = false;
        }
        self.apply(port, change);
        self.place(port);
    }

    /// Carry out what the trader pressed; a refusal is left as the toast.
    pub fn press(
        &mut self,
        port: &mut dyn AccountsPort,
        source: SourceFacts,
        press: RoutePress,
        now_ms: i64,
    ) {
        let ack = matches!(press, RoutePress::AckReconcile(_));
        let word = (self.facts(port, source).account.filter(|_| ack)).map_or("SIM", Route::word);
        let refused = match press {
            RoutePress::ToggleList => {
                self.sheet_open = !self.sheet_open;
                Ok(())
            }
            RoutePress::OpenList => {
                self.sheet_open = true;
                Ok(())
            }
            RoutePress::Click(route) => self
                .request(port, source, RouteRequest::new(route, Actor::Trader, None))
                .map(|()| self.sheet_open = self.route.leaving()),
            RoutePress::HoldStart => self.hold_start(port, source, now_ms),
            RoutePress::HoldStill => {
                self.hold_seen = self.route.hold_progress(now_ms).is_some();
                Ok(())
            }
            RoutePress::HoldRelease => {
                self.hold_release(port, source, now_ms);
                Ok(())
            }
            RoutePress::Leave(None) => {
                self.route.cancel_leave();
                Ok(())
            }
            RoutePress::AckReconcile(rev) => self.ack(port, Actor::Trader, rev, now_ms),
            RoutePress::HoldToClear { .. }
            | RoutePress::ProtectAgain
            | RoutePress::SwitchBroker => Ok(()),
            RoutePress::Leave(Some(leave)) => self
                .request(
                    port,
                    source,
                    RouteRequest::new(Route::Sim, Actor::Trader, Some(leave)),
                )
                .map(|()| self.sheet_open = false),
        };
        if let Err(refusal) = refused
            && refusal != Refusal::ExposureNeedsChoice
        {
            self.toast = Some(format!("{word}: {}", refusal.sentence()));
        }
    }

    pub fn cancel_leave(&mut self) {
        self.route.cancel_leave();
    }

    /// Why an order from `actor` on the active chart is refused, if it is:
    /// nobody's while the route reconnects, an agent's unless the route is armed
    /// and opened to agents, and never on a venue parked at the broker.
    #[must_use]
    pub fn write_block(
        &self,
        port: &dyn AccountsPort,
        actor: Actor,
        allow_agent_orders: bool,
    ) -> Option<Refusal> {
        if let Some(refusal) = self.route.write_block(actor, allow_agent_orders) {
            return Some(refusal);
        }
        if actor == Actor::Trader {
            return None;
        }
        let parked = !self.route.route().is_broker()
            && port
                .account(port.active_tab())
                .is_some_and(PaperAccount::broker_shown);
        parked.then_some(Refusal::ParkedAtBroker)
    }

    /// The sentence waiting for the trader, once.
    pub fn take_toast(&mut self) -> Option<String> {
        self.toast.take()
    }

    /// Drain the venue wherever it sits and hand it the time, so a link
    /// with a heartbeat can be declared lost while it says nothing.
    fn poll(&mut self, port: &mut dyn AccountsPort, now_ms: i64) -> Vec<VenueNotice> {
        if let Some(loose) = self.loose.as_mut() {
            loose.clock(now_ms);
            let mut events = loose.poll();
            events.extend(loose.tick(now_ms));
            return events
                .into_iter()
                .filter_map(|event| match event {
                    quantick_trading::VenueEvent::Notice(notice) => Some(notice),
                    _ => None,
                })
                .collect();
        }
        let Some(home) = self.home else {
            return Vec::new();
        };
        match port.account_mut(home) {
            Some(account) => account.poll_broker(now_ms),
            // The tab closed and took the venue; the next request builds a fresh one.
            None => {
                self.home = None;
                Vec::new()
            }
        }
    }

    fn apply(&mut self, port: &mut dyn AccountsPort, change: RouteChange) {
        let RouteChange::ToSim { flatten } = change else {
            return;
        };
        let Some(account) = self.home.and_then(|home| port.account_mut(home)) else {
            return;
        };
        if flatten {
            // Still routed: the flatten reaches the broker, then it parks.
            let _ = account.flatten();
        }
        account.park_broker();
    }

    /// Keep the venue where a close's result is still unread, and send it back
    /// for one that filled since it left: each [`EXIT_READ_MS`] at most.
    fn read_results(&mut self, port: &mut dyn AccountsPort, now_ms: i64) {
        self.reads_on = false;
        let Some(home) = self.home.filter(|_| self.route.route().is_broker()) else {
            self.reading = None;
            return;
        };
        self.mark_unread(port);
        let active = port.active_tab();
        let asked = (port.account_mut(active)).is_some_and(PaperAccount::take_exit_asked);
        if home == active {
            self.reading = None;
            self.visiting = false;
            let rested = |at: i64| now_ms.saturating_sub(at) >= BETWEEN_READS_MS;
            if !self.visited.is_none_or(rested) {
                return;
            }
            let filled = port.tabs().into_iter().find(|&tab| {
                (port.account(tab).filter(|account| account.left_unread()))
                    .zip(self.venue(port))
                    .is_some_and(|(account, venue)| {
                        venue.readout(account.symbol()).fill_to_fetch.surely()
                    })
            });
            if let Some(tab) = filled {
                self.move_to(port, tab);
                self.reading = Some(now_ms);
                self.reads_on = true;
                self.visited = Some(now_ms);
                self.visiting = true;
            }
        } else if (self.home_account(port)).is_some_and(PaperAccount::exit_unread) {
            let since = *self.reading.get_or_insert(now_ms);
            // What is left of a close filled in part comes another time.
            let partly = self.visiting
                && (self.venue(port))
                    .is_some_and(|venue| venue.is_read() && venue.closes_in_flight() > 0);
            if asked || partly {
                self.reading = Some(now_ms.saturating_sub(EXIT_READ_MS));
            } else {
                self.reads_on = now_ms.saturating_sub(since) < EXIT_READ_MS;
            }
        } else {
            self.reading = None;
        }
    }

    /// Mark the tabs of other assets with a result the venue has not read, and
    /// hold entries where it is until it has.
    fn mark_unread(&self, port: &mut dyn AccountsPort) {
        let Some((at, venue)) =
            (self.home_account(port).map(PaperAccount::symbol)).zip(self.venue(port))
        else {
            return;
        };
        let mut waits = false;
        let mut marks = Vec::new();
        for tab in port.tabs() {
            let Some(account) = port.account(tab) else {
                continue;
            };
            let (away, was) = (account.symbol() != at, account.left_unread());
            let unread = if away {
                was || venue.readout(account.symbol()).exit_unread.may_be()
            } else {
                was && !venue.is_read()
            };
            waits |= away && unread;
            marks.push((tab, unread));
        }
        for (tab, unread) in marks {
            if let Some(account) = port.account_mut(tab) {
                account.mark_unread(unread);
                account.hold_entries(waits);
            }
        }
    }

    /// Keep the venue where the route wants it, held while it reconnects.
    fn place(&mut self, port: &mut dyn AccountsPort) {
        self.place_venue(port);
        let held = self.route.reconnecting_since().is_some();
        if let Some(account) = self.home.and_then(|home| port.account_mut(home)) {
            account.hold_broker(held);
        }
        let why = if self.stays_home(port) {
            HELD_ENTRY_BLOCK
        } else {
            STANDBY_ENTRY_BLOCK
        };
        let standby = self.waits(port).then(|| port.active_tab());
        if standby != self.standby
            && let Some(account) = self.standby.and_then(|tab| port.account_mut(tab))
        {
            account.stand_by(None);
        }
        if let Some(account) = standby.and_then(|tab| port.account_mut(tab)) {
            account.stand_by(Some(why));
            account.wait_for_read(self.reads_on);
        }
        self.standby = standby;
    }

    /// Whether the armed route waits away from the active chart.
    fn waits(&self, port: &dyn AccountsPort) -> bool {
        self.route.away() || (self.route.route().is_broker() && self.stays_home(port))
    }

    /// The trader's ack, on the account that holds the venue, at the told
    /// `now_ms`; what it could not do is left as the toast. With no account
    /// holding it there is no journal: an order in doubt and an exit not
    /// carried out are cleared and that is said. Nothing is sent.
    pub fn ack(
        &mut self,
        port: &mut dyn AccountsPort,
        by: Actor,
        rev: u64,
        now_ms: i64,
    ) -> Result<(), Refusal> {
        if by == Actor::Agent {
            return Err(Refusal::AgentCannotAckReconcile);
        }
        let said = if let Some(home) = self.home.and_then(|key| port.account_mut(key)) {
            home.ack_reconcile(rev, now_ms)
        } else {
            let loose = self.loose.as_mut().ok_or(Refusal::NoAccount)?;
            let report = loose.reconcile();
            let doubts = report.unacked().any(Mismatch::is_doubt);
            // Any other mismatch must be journaled, so it waits for an account.
            let exits = report.unacked().any(Mismatch::is_unsent)
                && report.unacked().all(|m| m.is_doubt() || m.is_unsent());
            if !doubts && !exits {
                return Err(Refusal::NoAccount);
            }
            let cleared = if doubts {
                loose.ack_doubts(rev)
            } else {
                Ok(())
            };
            cleared.and_then(|()| {
                if !exits {
                    return Ok(Some(NOT_RECORDED.to_owned()));
                }
                match loose.ack_reconcile(rev) {
                    Ok(()) if doubts => Ok(Some(BOTH_NOT_RECORDED.to_owned())),
                    Ok(()) => Ok(Some(EXIT_NOT_RECORDED.to_owned())),
                    // The doubts are gone already, so both are said.
                    Err(why) if doubts => Ok(Some(format!(
                        "{NOT_RECORDED}; the exit not carried out still waits: {why}"
                    ))),
                    Err(why) => Err(why),
                }
            })
        };
        if let Some(said) = said.map_err(Refusal::Reconcile)? {
            self.toast = Some(said);
        }
        Ok(())
    }

    /// The tab whose account holds the venue, if one does.
    #[must_use]
    pub(super) fn home_tab(&self) -> Option<u64> {
        self.home
    }

    /// The account the venue sits in, if it sits in one.
    #[must_use]
    pub fn home_account<'a>(&self, port: &'a dyn AccountsPort) -> Option<&'a PaperAccount> {
        port.account(self.home?)
    }

    /// Keep the venue where the route wants it: in the active chart's account
    /// while armed, where it was while that chart cannot route, parked while
    /// exposure stays open, unattached once idle.
    fn place_venue(&mut self, port: &mut dyn AccountsPort) {
        let active = port.active_tab();
        if self.route.route().is_broker() {
            if self.waits(port) {
                return;
            }
            if self.home == Some(active) {
                if let Some(account) = port.account_mut(active) {
                    account.resume_broker();
                }
                return;
            }
            self.move_to(port, active);
            return;
        }
        let Some(home) = self.home else { return };
        let Some(account) = port.account_mut(home) else {
            self.home = None;
            return;
        };
        account.park_broker();
        if !account.broker_exposed() {
            self.loose = account.detach_broker();
            self.home = None;
        }
    }

    /// Attach the venue to `tab`'s account, taking it from where it is.
    fn move_to(&mut self, port: &mut dyn AccountsPort, tab: u64) {
        let open = (self.home_account(port)).map(PaperAccount::broker_open_on);
        let venue = match self.loose.take() {
            Some(venue) => Some(venue),
            None => self
                .home
                .and_then(|home| port.account_mut(home))
                .and_then(PaperAccount::detach_broker),
        };
        match (venue, port.account_mut(tab)) {
            (Some(venue), Some(account)) => {
                account.attach_broker(venue);
                account.expect_open(open.unwrap_or_default());
                self.home = Some(tab);
                self.mark_unread(port);
            }
            (venue, _) => {
                self.loose = venue;
                self.home = None;
            }
        }
    }
}
