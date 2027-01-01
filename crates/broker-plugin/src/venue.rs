//! [`PluginVenue`]: the state machine and a link, behind the trading ports.

use quantick_engine::Trade;
use quantick_trading::broker::{HaltedAccount, KillBridge, SymbolReadout};
use quantick_trading::reconcile::ReconcileReport;
use quantick_trading::{
    AccountFacts, Book, Bracket, BracketTarget, BrokerVenue, CloseAmount, LinkState, Order,
    OrderId, OrderIntent, Position, TradeOrigin, TradingVenue, VenueEvent,
};
use rust_decimal::Decimal;

use crate::link::{ExecEvent, ExecLink};
use crate::machine::{PluginCore, PluginVenueConfig};

/// A venue that executes through a plugin. Every write returns at once with what
/// was sent; the plugin's answers arrive from [`BrokerVenue::poll`] or
/// [`TradingVenue::on_trade`], and [`BrokerVenue::tick`] judges the time.
pub struct PluginVenue {
    core: PluginCore,
    link: Box<dyn ExecLink>,
    heard: Vec<ExecEvent>,
}

impl std::fmt::Debug for PluginVenue {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PluginVenue")
            .field("core", &self.core)
            .finish_non_exhaustive()
    }
}

impl PluginVenue {
    /// A venue for the chart symbol `chart`, on a link whose session may not have
    /// started yet.
    #[must_use]
    pub fn new(config: PluginVenueConfig, chart: &str, link: Box<dyn ExecLink>) -> Self {
        Self {
            core: PluginCore::new(config, chart),
            link,
            heard: Vec::new(),
        }
    }

    /// Number every request above `last`, the highest an earlier run may have used.
    #[must_use]
    pub fn after_request(mut self, last: u64) -> Self {
        self.core.start_after(last);
        self
    }

    /// See [`PluginCore::with_stop_offset`].
    #[must_use]
    pub fn with_stop_offset(mut self, ticks: u32) -> Self {
        self.core = self.core.with_stop_offset(ticks);
        self
    }

    /// Set the stop and target that were wanted here again, with the same levels.
    pub fn protect_again(&mut self) -> Vec<VenueEvent> {
        self.write(PluginCore::protect_again)
    }

    /// What is wrong with the stop of the open position, if one was wanted.
    #[must_use]
    pub fn stop_trouble(&self) -> Option<&'static str> {
        self.core.stop_trouble()
    }

    /// The same with the ids of the orders it is about.
    #[must_use]
    pub fn stop_trouble_in_full(&self) -> Option<String> {
        self.core.stop_trouble_in_full()
    }

    /// Ask the plugin for its state again.
    pub fn refresh(&mut self) {
        self.write(PluginCore::ask);
    }

    /// The position before it became unknown, to be shown as "last known" and
    /// never calculated with.
    #[must_use]
    pub fn last_known_position(&self) -> Option<&Position> {
        self.core.last_known_position()
    }

    /// Act, then send what that queued: once, to the session it was queued for.
    fn write<T>(&mut self, act: impl FnOnce(&mut PluginCore) -> T) -> T {
        self.core.hold_entries(self.link.entry_block());
        self.core.hold_exits(!self.link.takes_exits());
        self.core.hold_leaving(self.link.ends_for_good());
        let done = act(&mut self.core);
        for (session, message) in self.core.take_outbox() {
            self.link.send(session, message);
        }
        self.link.hold_end(self.core.needs_session());
        done
    }
}

impl TradingVenue for PluginVenue {
    fn submit(&mut self, intent: OrderIntent) -> Vec<VenueEvent> {
        self.write(|core| core.submit(intent))
    }

    fn amend_price(&mut self, id: OrderId, price: Decimal) -> Vec<VenueEvent> {
        self.write(|core| core.amend_price(id, price))
    }

    fn amend_bracket(&mut self, target: BracketTarget, bracket: Bracket) -> Vec<VenueEvent> {
        self.write(|core| core.amend_bracket(target, bracket))
    }

    fn cancel(&mut self, id: OrderId) -> Vec<VenueEvent> {
        self.write(|core| core.cancel(id))
    }

    fn close(&mut self, amount: CloseAmount) -> Vec<VenueEvent> {
        self.write(|core| core.close(amount))
    }

    fn flatten(&mut self) -> Vec<VenueEvent> {
        self.write(PluginCore::flatten)
    }

    fn halt(&mut self) -> Vec<VenueEvent> {
        self.write(PluginCore::halt)
    }

    fn resume(&mut self) -> Vec<VenueEvent> {
        self.core.resume();
        Vec::new()
    }

    fn halted(&self) -> bool {
        self.core.halted()
    }

    fn on_trade(&mut self, trade: &Trade) -> Vec<VenueEvent> {
        self.core.seed(trade);
        self.poll()
    }

    fn seed(&mut self, trade: &Trade) {
        self.core.seed(trade);
    }

    fn reset(&mut self) -> Vec<VenueEvent> {
        self.core.reset()
    }

    fn mark_price(&self) -> Option<Decimal> {
        self.core.mark_price()
    }

    fn mark_timestamp_ms(&self) -> Option<i64> {
        self.core.mark_timestamp_ms()
    }

    fn book(&self) -> &Book {
        self.core.book()
    }

    fn position_unknown(&self) -> bool {
        self.core.position_unknown()
    }

    fn working_orders(&self) -> &[Order] {
        self.core.working_orders()
    }

    fn in_flight(&self) -> usize {
        self.core.in_flight()
    }

    fn closing(&self) -> Decimal {
        self.core.closing()
    }

    fn in_flight_entries(&self, out: &mut Vec<OrderId>) {
        out.extend(self.core.entries_in_flight().iter().map(|order| order.id));
    }

    fn in_flight_entry(&self, id: OrderId) -> Option<&Order> {
        let mut entries = self.core.entries_in_flight().iter();
        entries.find(|order| order.id == id)
    }

    /// Never while nobody knows the position, or the broker has not stated it.
    fn is_idle(&self) -> bool {
        self.position().is_none()
            && !self.position_unknown()
            && !self.core.position_inferred()
            && self.working_orders().is_empty()
            && self.in_flight() == 0
            && !self.core.holds_a_set()
    }
}

impl BrokerVenue for PluginVenue {
    fn poll(&mut self) -> Vec<VenueEvent> {
        let mut heard = std::mem::take(&mut self.heard);
        self.link.poll(&mut heard);
        let mut events = Vec::new();
        for event in heard.drain(..) {
            events.extend(self.write(|core| core.on_event(event)));
        }
        self.heard = heard;
        events
    }

    fn clock(&mut self, now_ms: i64) {
        self.core.tell_time(now_ms);
    }

    fn tick(&mut self, now_ms: i64) -> Vec<VenueEvent> {
        self.write(|core| core.on_clock(now_ms))
    }

    fn set_symbol(&mut self, symbol: &str) -> Vec<VenueEvent> {
        self.write(|core| core.set_symbol(symbol))
    }

    fn account(&self) -> Option<&AccountFacts> {
        self.core.account()
    }

    fn link_state(&self) -> LinkState {
        self.core.link_state()
    }

    fn entry_block(&self) -> Option<&'static str> {
        self.core.entry_block()
    }

    /// Orders only: the account nets, so a foreign position is part of the one
    /// net position.
    fn foreign_counts(&self) -> (usize, usize) {
        (0, self.core.foreign_orders())
    }

    fn order_ref(&self, id: OrderId) -> Option<u64> {
        self.core.order_ref(id)
    }

    fn closes_in_flight(&self) -> usize {
        self.core.closes_in_flight()
    }

    fn exit_waits(&self) -> bool {
        self.core.exit_waits()
    }

    fn unclear_closes(&self) -> Vec<String> {
        self.core.unclear_closes()
    }

    fn flatten_by_hand(&mut self, hand: &TradeOrigin, beside: &[String]) -> Vec<VenueEvent> {
        self.write(|core| core.flatten_by_hand(hand, beside))
    }

    fn close_by_hand(
        &mut self,
        hand: &TradeOrigin,
        amount: CloseAmount,
        beside: &[String],
        warning: &'static str,
    ) -> Vec<VenueEvent> {
        self.write(|core| core.close_by_hand(hand, amount, beside, warning))
    }

    /// An order in doubt holds every entry, a close included, so there is never one
    /// to be warned about.
    fn reverse_by_hand(
        &mut self,
        intent: OrderIntent,
        _beside: &[String],
        _warning: &'static str,
    ) -> Vec<VenueEvent> {
        self.submit(intent)
    }

    fn others_in_flight(&self) -> usize {
        let unclear = self.core.unclear_closes().len();
        self.core.in_flight().saturating_sub(unclear)
    }

    fn state_reads(&self) -> u64 {
        self.core.state_reads()
    }

    fn is_read(&self) -> bool {
        self.core.is_read()
    }

    fn position_proven(&self) -> bool {
        self.core.position_proven()
    }

    fn readout(&self, symbol: &str) -> SymbolReadout {
        self.core.readout(symbol)
    }

    fn position_ref(&self) -> Option<u64> {
        None
    }

    fn is_acknowledged(&self, id: OrderId) -> bool {
        self.core.is_acknowledged(id)
    }

    fn wanted_price(&self, id: OrderId) -> Option<Decimal> {
        self.core.wanted_price(id)
    }

    fn wanted_levels(&self) -> Bracket {
        self.core.wanted_levels()
    }

    fn pair_is_apart(&self) -> bool {
        self.core.pair_is_apart()
    }

    fn kill_bridge(&self) -> KillBridge {
        self.core.kill_bridge()
    }

    fn hold_halt(&mut self, accounts: &[HaltedAccount]) -> Vec<VenueEvent> {
        self.write(|core| core.hold_halt(accounts));
        Vec::new()
    }

    fn stops_rest_at_broker(&self) -> bool {
        self.core.stops_rest_at_broker()
    }

    fn stop_trouble_in_full(&self) -> Option<String> {
        self.core.stop_trouble_in_full()
    }

    fn has_stop_to_set_again(&self) -> bool {
        self.core.has_stop_to_set_again()
    }

    fn protect_again(&mut self) -> Vec<VenueEvent> {
        PluginVenue::protect_again(self)
    }

    fn reconcile(&self) -> ReconcileReport {
        self.core.reconcile_report()
    }

    fn ack_reconcile(&mut self, revision: u64) -> Result<(), &'static str> {
        self.core.ack_reconcile(revision)
    }

    fn doubt_on(&self) -> Option<String> {
        self.core.doubt_on()
    }

    fn ack_doubts(&mut self, revision: u64) -> Result<(), &'static str> {
        self.core.ack_doubts(revision)
    }
}
