//! [`PluginVenue`]: the state machine and a link, behind the trading ports.

use quantick_engine::Trade;
use quantick_trading::broker::KillBridge;
use quantick_trading::reconcile::ReconcileReport;
use quantick_trading::{
    AccountFacts, Book, Bracket, BracketTarget, BrokerVenue, CloseAmount, LinkState, Order,
    OrderId, OrderIntent, TradingVenue, VenueEvent,
};
use rust_decimal::Decimal;

use crate::link::{ExecEvent, ExecLink};
use crate::machine::{PluginCore, PluginVenueConfig};

/// A venue that executes through a plugin. Every write returns at once with
/// what was sent; the plugin's answers arrive from [`BrokerVenue::poll`] or
/// [`TradingVenue::on_trade`], and [`BrokerVenue::tick`] judges the time.
pub struct PluginVenue {
    core: PluginCore,
    link: Box<dyn ExecLink>,
    scratch: Vec<ExecEvent>,
}

impl std::fmt::Debug for PluginVenue {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PluginVenue")
            .field("core", &self.core)
            .finish_non_exhaustive()
    }
}

impl PluginVenue {
    /// A venue for the chart symbol `chart`, on a link whose session may not
    /// have started yet.
    #[must_use]
    pub fn new(config: PluginVenueConfig, chart: &str, link: Box<dyn ExecLink>) -> Self {
        Self {
            core: PluginCore::new(config, chart),
            link,
            scratch: Vec::new(),
        }
    }

    fn write(&mut self, act: impl FnOnce(&mut PluginCore) -> Vec<VenueEvent>) -> Vec<VenueEvent> {
        let events = act(&mut self.core);
        for message in self.core.take_outbox() {
            self.link.send(message);
        }
        events
    }
}

impl TradingVenue for PluginVenue {
    fn submit(&mut self, intent: OrderIntent) -> Vec<VenueEvent> {
        self.write(|core| core.submit(intent))
    }

    fn amend_price(&mut self, id: OrderId, price: Decimal) -> Vec<VenueEvent> {
        self.write(|core| core.amend_price(id, price))
    }

    fn amend_bracket(&mut self, _target: BracketTarget, _bracket: Bracket) -> Vec<VenueEvent> {
        PluginCore::refuse_bracket()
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
        self.write(PluginCore::resume)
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
        self.write(PluginCore::reset)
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

    fn working_orders(&self) -> &[Order] {
        self.core.working_orders()
    }

    fn in_flight(&self) -> usize {
        self.core.in_flight()
    }

    fn in_flight_entries(&self, out: &mut Vec<OrderId>) {
        out.extend(self.core.entries_in_flight().iter().map(|order| order.id));
    }

    fn in_flight_entry(&self, id: OrderId) -> Option<&Order> {
        let mut entries = self.core.entries_in_flight().iter();
        entries.find(|order| order.id == id)
    }
}

impl BrokerVenue for PluginVenue {
    fn poll(&mut self) -> Vec<VenueEvent> {
        let mut heard = std::mem::take(&mut self.scratch);
        self.link.poll(&mut heard);
        let mut events = Vec::new();
        for event in heard.drain(..) {
            events.extend(self.write(|core| core.on_event(event)));
        }
        self.scratch = heard;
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

    fn status_line(&self) -> Option<&str> {
        self.core.status_line()
    }

    /// Orders only: the account nets, so a foreign position is part of the one
    /// net position and shows as a mismatch with the book.
    fn foreign_counts(&self) -> (usize, usize) {
        (0, self.core.foreign_orders())
    }

    fn order_ref(&self, id: OrderId) -> Option<u64> {
        self.core.order_ref(id)
    }

    fn position_ref(&self) -> Option<u64> {
        None
    }

    fn is_acknowledged(&self, id: OrderId) -> bool {
        self.core.is_acknowledged(id)
    }

    fn kill_bridge(&self) -> KillBridge {
        self.core.kill_bridge()
    }

    fn reconcile(&self) -> ReconcileReport {
        self.core.reconcile_report()
    }

    fn ack_reconcile(&mut self, revision: u64) -> Result<(), &'static str> {
        self.core.ack_reconcile(revision)
    }
}
