//! The plugin venue's decisions, with no I/O: intents become protocol
//! messages, the plugin's messages become [`VenueEvent`]s and read state.
//!
//! Time comes in through [`PluginCore::on_clock`], the session through
//! [`PluginCore::on_event`], and messages leave through
//! [`PluginCore::take_outbox`]. The same calls give the same answers.
//!
//! The book holds what this side can explain: the position it found at the
//! first snapshot and the fills since. The plugin's own net position is kept
//! beside it and compared, never copied over it.

mod reconcile;

use std::collections::{BTreeMap, BTreeSet};

use quantick_engine::{Side, Trade};
use quantick_plugin_protocol::{
    self as wire, EntryGate, HostToPluginMsg, OrderPlace, PluginExecution, PositionReport,
    StopStyle,
};
use quantick_trading::broker::KillBridge;
use quantick_trading::reconcile::{
    ACCOUNT_UNREAD, Mismatch, MismatchKind, OrderLine, Persisting, ReconcileReport, UNRECONCILED,
};
use quantick_trading::{
    AccountFacts, Book, CancelReason, CloseAmount, EntryKind, LinkState, Order, OrderId,
    OrderIntent, OrderRole, RejectReason, VenueEvent, VenueNotice, VenueRequest,
};
use rust_decimal::Decimal;

pub const LINK_DOWN: &str = "the execution plugin cannot reach the broker - nothing was sent";
pub const INCOMPATIBLE: &str = "the execution plugin speaks another version of the protocol - update the plugin or this application";
pub const NO_STATE: &str =
    "the plugin has not reported this symbol's orders and position yet - wait a moment";
pub const NO_ACCOUNT: &str = "the plugin has not said which account it is on yet - wait a moment";
pub const NOT_NETTING: &str = "this account hedges positions, or its mode is unknown - only an account with one net position per symbol is traded here";
pub const NO_CLOCK: &str = "the venue has not been handed the time yet - wait a moment";
pub const UNMAPPED: &str = "this chart's symbol is not in the plugin's symbol map - add it under [broker.plugins] in the config";
pub const EXPIRED: &str = "this symbol's mapping has expired - name the new contract under [broker.plugins] in the config; closing still works";
pub const NO_STATUS: &str = "the plugin has not said yet whether it takes new entries";
pub const ENTRIES_BLOCKED: &str =
    "the plugin takes no new entries now - cancel, close and flatten still work";
pub const FLATTEN_PENDING: &str = "flatten sent, not confirmed - a second one could reverse the position, so it waits for the broker's own state";
pub const OUTCOME_UNKNOWN: &str = "an order was sent and its outcome is unknown - check it at the broker, then acknowledge it in the Trading panel (trade.reconcile.ack)";
pub const FOREIGN_ORDERS: &str = "an order this application did not place is working on this symbol - new entries wait until it is gone";
pub const PRICE_UNCHECKED: &str = "no price of the execution symbol to check the chart against yet - entries wait for the plugin's first quote";
pub const PRICE_GAP: &str = "the chart's price and the execution symbol's price are too far apart - check the symbol map before trading";
pub const OFF_GRID: &str = "the price is not on this contract's tick - move it to a whole tick";
pub const NO_BRACKET: &str =
    "this venue does not carry a stop or target yet - place the order without one";
pub const NO_CANCEL_AT: &str =
    "the broker has no native cancel-at price - place the limit without one";
pub const NO_FLAT_ONLY: &str =
    "the broker cannot hold an order that fills only while flat - place it without that condition";
pub const NOT_ACKNOWLEDGED: &str =
    "the broker has not confirmed this order yet - wait for it, then change it";
pub const CHANGE_PENDING: &str = "the last change to this order is not answered yet - wait for it";
pub const CLOSE_PENDING: &str =
    "orders already sent may close all of this position - a second close could reverse it";
pub const POSITION_UNKNOWN: &str =
    "the open position is not known for certain, so a close cannot be sized safely - use flatten";

/// How long an answer is waited for before its outcome is called unknown.
pub const UNANSWERED_MS: i64 = 3_000;
/// Silence for this long and the session is declared lost.
pub const STALE_AFTER_MS: i64 = 6_000;
/// How often a snapshot is asked for again while something is unsettled.
pub const SNAPSHOT_EVERY_MS: i64 = 2_000;

/// What a chart symbol trades as.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MappedSymbol {
    pub symbol: String,
    /// The price step entries must sit on.
    pub tick: Decimal,
    /// From this moment new entries are refused; exits never are.
    pub until_ms: Option<i64>,
}

/// Chart symbol to execution symbol.
pub type ExecSymbols = BTreeMap<String, MappedSymbol>;

/// What the venue is told once, at construction.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PluginVenueConfig {
    /// Unique per run of the application, and the first half of every order
    /// id: a run that reused one could name an earlier run's orders.
    pub run: String,
    pub symbols: ExecSymbols,
    /// Read the account as REAL whatever the plugin says of it.
    pub treat_as_real: bool,
    /// How far the chart's price may sit from the execution symbol's for an
    /// entry to go; `None` compares nothing.
    pub max_price_gap_percent: Option<Decimal>,
    /// How far past its trigger a stop's limit sits, at a venue whose stops
    /// become limit orders.
    pub stop_limit_offset_ticks: u32,
}

/// What is known of an own order.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Fate {
    /// Sent, nothing heard.
    Sent,
    /// The plugin holds it; the broker may not.
    Queued,
    Working,
    /// It may be live, filled or never placed. Blocks entries.
    Unknown,
    /// Unknown, and acknowledged by the trader. A late report revives it.
    Dropped,
    Final,
}

/// An own order, kept after it ends so a late report still finds it.
#[derive(Debug, Clone)]
struct Tracked {
    wire: String,
    symbol: String,
    /// As placed: the quantity is the whole of it.
    order: Order,
    /// Takes a position off (`role: "close"`).
    closing: bool,
    fate: Fate,
    filled: Decimal,
    /// Filled quantity times average price, while every fill came priced.
    value: Option<Decimal>,
    venue_ref: Option<u64>,
    /// Who asked for its end, so its cancellation says so.
    cancel: Option<CancelReason>,
    amending: bool,
    sent_ms: Option<i64>,
    /// The first request number handed out after it was sent: a snapshot
    /// asked for from there on must name it.
    asked_from: u64,
}

impl Tracked {
    fn live(&self) -> bool {
        !matches!(self.fate, Fate::Dropped | Fate::Final)
    }

    fn left(&self) -> Decimal {
        (self.order.quantity.saturating_sub(self.filled)).max(Decimal::ZERO)
    }

    fn on_market(&self) -> bool {
        self.order.kind == EntryKind::Market
    }
}

/// A cancel or an amend waiting for its `request_result`.
#[derive(Debug, Clone)]
struct Request {
    id: OrderId,
    /// The price an amend replaced.
    amended_from: Option<Option<Decimal>>,
    sent_ms: Option<i64>,
}

/// The one flatten in flight on a symbol.
#[derive(Debug, Clone, Default)]
struct Flatten {
    request: u64,
    sent_ms: Option<i64>,
    /// Snapshots asked for from this request number on judge it: set once the
    /// plugin has answered, or can no longer be expected to. An earlier one may
    /// show the position open while the flatten is still at work.
    judged_from: Option<u64>,
    /// The plugin refused it, and the trader has read so.
    refused: bool,
    /// What its closing orders have filled, by venue reference.
    fills: BTreeMap<String, (Decimal, Option<Decimal>)>,
}

#[derive(Debug, Default)]
struct Mark {
    price: Option<Decimal>,
    ms: i64,
    agg_id: u64,
}

/// The plugin venue's state machine. See the module doc.
#[derive(Debug)]
pub struct PluginCore {
    config: PluginVenueConfig,
    chart: String,
    mapped: Option<MappedSymbol>,

    /// The hello of the session, while there is one.
    execution: Option<PluginExecution>,
    incompatible: bool,
    link: LinkState,
    /// The session is open and has gone silent.
    stale: bool,
    heard: bool,
    alive_at: Option<i64>,
    clock: Option<i64>,
    /// The plugin's own link to the broker, once this session said.
    broker_up: Option<bool>,
    broker_sentence: Option<String>,
    account: Option<AccountFacts>,
    /// This session named the account.
    account_fresh: bool,
    gate: Option<EntryGate>,
    gate_sentence: Option<String>,

    next_order: u64,
    next_request: u64,
    orders: BTreeMap<OrderId, Tracked>,
    by_wire: BTreeMap<String, OrderId>,
    /// Own resting orders and market entries on the symbol: views of `orders`.
    working: Vec<Order>,
    entries: Vec<Order>,
    requests: BTreeMap<u64, Request>,
    flattens: BTreeMap<String, Flatten>,
    halted: bool,
    /// A halt found no link: its sweep goes out when there is one.
    halt_owed: bool,

    /// Snapshots asked for and not answered this session.
    snapshots: BTreeSet<u64>,
    asked_ms: Option<i64>,
    /// A complete snapshot of the symbol arrived this session.
    synced: bool,

    book: Book,
    /// The net position the book explains, bought positive.
    booked: Decimal,
    /// The first complete snapshot of the symbol set the book's start.
    baselined: bool,
    /// The open position's entry price is a guess, so no round trip is booked
    /// against it.
    entry_guessed: bool,
    /// The net position as the plugin last said, this session.
    reported: Option<PositionReport>,
    /// Net positions left open on symbols the chart has moved on from.
    left_behind: BTreeMap<String, Decimal>,
    /// Working orders on the symbol this side did not place.
    foreign: BTreeSet<String>,
    persisting: Persisting,
    unreconciled: Vec<Mismatch>,
    revision: u64,

    mark: Mark,
    /// The execution symbol's last price, this session.
    last: Option<Decimal>,
    outbox: Vec<HostToPluginMsg>,
}

impl PluginCore {
    #[must_use]
    pub fn new(config: PluginVenueConfig, chart: &str) -> Self {
        let mapped = config.symbols.get(chart).cloned();
        Self {
            config,
            chart: chart.to_owned(),
            mapped,
            execution: None,
            incompatible: false,
            link: LinkState::NeverConnected,
            stale: false,
            heard: false,
            alive_at: None,
            clock: None,
            broker_up: None,
            broker_sentence: None,
            account: None,
            account_fresh: false,
            gate: None,
            gate_sentence: None,
            next_order: 1,
            next_request: 1,
            orders: BTreeMap::new(),
            by_wire: BTreeMap::new(),
            working: Vec::new(),
            entries: Vec::new(),
            requests: BTreeMap::new(),
            flattens: BTreeMap::new(),
            halted: false,
            halt_owed: false,
            snapshots: BTreeSet::new(),
            asked_ms: None,
            synced: false,
            book: Book::off_tape(),
            booked: Decimal::ZERO,
            baselined: false,
            entry_guessed: false,
            reported: None,
            left_behind: BTreeMap::new(),
            foreign: BTreeSet::new(),
            persisting: Persisting::default(),
            unreconciled: Vec::new(),
            revision: 0,
            mark: Mark::default(),
            last: None,
            outbox: Vec::new(),
        }
    }

    // --- gates ------------------------------------------------------------

    /// Why nothing can reach the broker now: the only thing an exit asks.
    fn reach_block(&self) -> Option<&'static str> {
        if self.incompatible {
            return Some(INCOMPATIBLE);
        }
        let reached = self.execution.is_some() && !self.stale && self.broker_up != Some(false);
        (!reached).then_some(LINK_DOWN)
    }

    /// Why a new entry would be refused now, if it would.
    #[must_use]
    pub fn entry_block(&self) -> Option<&'static str> {
        if let Some(sentence) = self.reach_block() {
            return Some(sentence);
        }
        let Some(mapped) = &self.mapped else {
            return Some(UNMAPPED);
        };
        let Some(account) = self.account.as_ref().filter(|_| self.account_fresh) else {
            return Some(NO_ACCOUNT);
        };
        if !account.margin_mode.nets() {
            return Some(NOT_NETTING);
        }
        if self.link != LinkState::Up || !self.synced {
            return Some(NO_STATE);
        }
        let Some(now_ms) = self.clock else {
            return Some(NO_CLOCK);
        };
        if mapped.until_ms.is_some_and(|until| now_ms >= until) {
            return Some(EXPIRED);
        }
        match self.gate {
            None => return Some(NO_STATUS),
            Some(EntryGate::Blocked) => return Some(ENTRIES_BLOCKED),
            Some(EntryGate::Allowed) => {}
        }
        if self.flattens.contains_key(&mapped.symbol) {
            return Some(FLATTEN_PENDING);
        }
        if self.any_unknown() {
            return Some(OUTCOME_UNKNOWN);
        }
        if !self.foreign.is_empty() {
            return Some(FOREIGN_ORDERS);
        }
        if self.position_inferred() {
            return Some(ACCOUNT_UNREAD);
        }
        if !self.unreconciled.is_empty() {
            return Some(UNRECONCILED);
        }
        self.price_block()
    }

    /// A wrong symbol map shows as two prices that have nothing in common.
    fn price_block(&self) -> Option<&'static str> {
        let percent = self.config.max_price_gap_percent?;
        let (Some(last), Some(mark)) = (self.last, self.mark.price) else {
            return Some(PRICE_UNCHECKED);
        };
        let gap = last.saturating_sub(mark).abs();
        let allowed = percent.saturating_mul(last.abs());
        (gap.saturating_mul(Decimal::ONE_HUNDRED) > allowed).then_some(PRICE_GAP)
    }

    fn any_unknown(&self) -> bool {
        self.orders.values().any(|own| own.fate == Fate::Unknown)
    }

    fn position_inferred(&self) -> bool {
        self.reported.as_ref().is_some_and(|said| said.inferred)
    }

    fn blocked(sentence: &'static str) -> Vec<VenueEvent> {
        Self::rejected(RejectReason::Blocked(sentence))
    }

    fn rejected(reason: RejectReason) -> Vec<VenueEvent> {
        vec![VenueEvent::Rejected(reason)]
    }

    fn off_grid(&self, price: Decimal) -> bool {
        let tick = self.mapped.as_ref().map_or(Decimal::ZERO, |m| m.tick);
        !(price.checked_rem(tick)).is_some_and(|rest| rest.is_zero())
    }

    // --- writes -----------------------------------------------------------

    pub fn submit(&mut self, intent: OrderIntent) -> Vec<VenueEvent> {
        if self.halted {
            return Self::rejected(RejectReason::KillHalted);
        }
        if let Some(sentence) = self.entry_block() {
            return Self::blocked(sentence);
        }
        if intent.quantity <= Decimal::ZERO {
            return Self::rejected(RejectReason::QuantityNotPositive);
        }
        if intent.price.is_some_and(|price| price <= Decimal::ZERO) {
            return Self::rejected(RejectReason::PriceNotPositive);
        }
        if !intent.bracket.is_empty() {
            return Self::refuse_bracket();
        }
        if intent.cancel_at.is_some() {
            return Self::blocked(NO_CANCEL_AT);
        }
        if intent.flat_only {
            return Self::blocked(NO_FLAT_ONLY);
        }
        if intent.price.is_some_and(|price| self.off_grid(price)) {
            return Self::blocked(OFF_GRID);
        }
        let order = self.new_order(intent, OrderRole::Entry);
        match self.place(order.clone(), false) {
            Ok(()) => vec![VenueEvent::Placed(order)],
            Err(sentence) => Self::blocked(sentence),
        }
    }

    #[must_use]
    pub fn refuse_bracket() -> Vec<VenueEvent> {
        Self::blocked(NO_BRACKET)
    }

    /// An order with the next id. The id is spent even if nothing is sent.
    fn new_order(&mut self, intent: OrderIntent, role: OrderRole) -> Order {
        let id = OrderId(self.next_order);
        self.next_order = self.next_order.saturating_add(1);
        Order {
            id,
            side: intent.side,
            kind: intent.kind,
            price: intent.price,
            quantity: intent.quantity,
            bracket: intent.bracket,
            cancel_at: None,
            flat_only: false,
            placed_ms: self.mark.ms,
            role,
            oco: None,
            reduce_only: role.is_protective(),
            origin: None,
        }
    }

    /// Send `order`, the only place an order-creating message is built. Its id
    /// was drawn for this call, so nothing here can send one twice.
    fn place(&mut self, order: Order, closing: bool) -> Result<(), &'static str> {
        let (Some(execution), Some(symbol)) = (&self.execution, self.symbol()) else {
            return Err(LINK_DOWN);
        };
        let wire = format!("{}-{}", self.config.run, order.id.0);
        let (kind, price, stop_price) = match order.kind {
            EntryKind::Market => (wire::OrderKind::Market, None, None),
            EntryKind::Limit => (wire::OrderKind::Limit, order.price, None),
            EntryKind::Stop => (wire::OrderKind::Stop, None, order.price),
        };
        let message = OrderPlace {
            id: wire.clone(),
            symbol: symbol.to_owned(),
            side: wire_side(order.side),
            kind,
            role: if closing {
                wire::OrderRole::Close
            } else {
                wire::OrderRole::Entry
            },
            quantity: order.quantity,
            price,
            stop_price,
            stop_limit: stop_price.and_then(|trigger| self.stop_limit(order.side, trigger)),
        };
        if message.validate(execution).is_err()
            || message
                .stop_limit
                .is_some_and(|limit| limit <= Decimal::ZERO)
        {
            return Err("this order does not fit the plugin's rules - nothing was sent");
        }
        self.by_wire.insert(wire.clone(), order.id);
        let own = Tracked {
            wire,
            symbol: message.symbol.clone(),
            closing,
            fate: Fate::Sent,
            filled: Decimal::ZERO,
            value: Some(Decimal::ZERO),
            venue_ref: None,
            cancel: None,
            amending: false,
            sent_ms: self.clock,
            asked_from: self.next_request,
            order,
        };
        self.orders.insert(own.order.id, own);
        self.outbox.push(HostToPluginMsg::OrderPlace(message));
        self.refresh_views();
        Ok(())
    }

    /// The limit a triggered stop rests at, where the venue has only those.
    fn stop_limit(&self, side: Side, trigger: Decimal) -> Option<Decimal> {
        let style = self.execution.as_ref()?.stops;
        let tick = self.mapped.as_ref()?.tick;
        let offset = tick.saturating_mul(Decimal::from(self.config.stop_limit_offset_ticks));
        (style == StopStyle::Limit).then(|| match side {
            Side::Buy => trigger.saturating_add(offset),
            Side::Sell => trigger.saturating_sub(offset),
        })
    }

    pub fn amend_price(&mut self, id: OrderId, price: Decimal) -> Vec<VenueEvent> {
        if price <= Decimal::ZERO {
            return Self::rejected(RejectReason::PriceNotPositive);
        }
        if let Some(sentence) = self.reach_block() {
            return Self::blocked(sentence);
        }
        let Some(own) = self.working.iter().find(|order| order.id == id).cloned() else {
            return Self::rejected(RejectReason::UnknownOrder(id));
        };
        if self.halted && own.price != Some(price) {
            return Self::rejected(RejectReason::KillHalted);
        }
        if self.off_grid(price) {
            return Self::blocked(OFF_GRID);
        }
        let (stop_price, limit) = match own.kind {
            EntryKind::Stop => (Some(price), None),
            _ => (None, Some(price)),
        };
        let stop_limit = stop_price.and_then(|trigger| self.stop_limit(own.side, trigger));
        let (request, sent_ms) = (self.next_request, self.clock);
        let Some(tracked) = self.orders.get_mut(&id) else {
            return Self::rejected(RejectReason::UnknownOrder(id));
        };
        if tracked.amending {
            return Self::blocked(CHANGE_PENDING);
        }
        if tracked.fate != Fate::Working {
            return Self::blocked(NOT_ACKNOWLEDGED);
        }
        tracked.amending = true;
        tracked.order.price = Some(price);
        self.outbox.push(HostToPluginMsg::OrderAmend {
            request,
            id: tracked.wire.clone(),
            price: limit,
            stop_price,
            stop_limit,
        });
        self.next_request = request.saturating_add(1);
        let waiting = Request {
            id,
            amended_from: Some(own.price),
            sent_ms,
        };
        self.requests.insert(request, waiting);
        self.refresh_views();
        vec![VenueEvent::Updated(Order {
            price: Some(price),
            ..own
        })]
    }

    /// Cancel an own order, whatever is known of it: working, unanswered or
    /// unknown, on this chart's symbol or another.
    pub fn cancel(&mut self, id: OrderId) -> Vec<VenueEvent> {
        if let Some(sentence) = self.reach_block() {
            return Self::blocked(sentence);
        }
        if !self.orders.get(&id).is_some_and(Tracked::live) {
            return Self::rejected(RejectReason::UnknownOrder(id));
        }
        self.send_cancel(id, CancelReason::User);
        Vec::new()
    }

    fn send_cancel(&mut self, id: OrderId, reason: CancelReason) {
        let (request, sent_ms) = (self.next_request, self.clock);
        let Some(own) = self.orders.get_mut(&id) else {
            return;
        };
        own.cancel = Some(reason);
        self.outbox.push(HostToPluginMsg::OrderCancel {
            request,
            id: own.wire.clone(),
        });
        self.next_request = request.saturating_add(1);
        let waiting = Request {
            id,
            amended_from: None,
            sent_ms,
        };
        self.requests.insert(request, waiting);
    }

    /// Close some or all of the position at the market, never more than is
    /// surely open: the smaller of what the book and the plugin say, less all
    /// that orders already sent may still take off.
    pub fn close(&mut self, amount: CloseAmount) -> Vec<VenueEvent> {
        if let Some(sentence) = self.reach_block() {
            return Self::blocked(sentence);
        }
        let Some(symbol) = self.symbol().map(str::to_owned) else {
            return Self::rejected(RejectReason::NoPosition);
        };
        if self.flattens.contains_key(&symbol) {
            return Self::blocked(FLATTEN_PENDING);
        }
        let said = (self.reported.as_ref()).filter(|said| self.synced && !said.inferred);
        let Some(net) = said.map(|said| said.net) else {
            self.ask(&symbol);
            return Self::blocked(POSITION_UNKNOWN);
        };
        if net.is_zero() && self.booked.is_zero() {
            return Self::rejected(RejectReason::NoPosition);
        }
        if net.is_zero() || self.booked.is_zero() || !same_sign(net, self.booked) {
            self.ask(&symbol);
            return Self::blocked(POSITION_UNKNOWN);
        }
        let side = reducing_side(net);
        let open = net.abs().min(self.booked.abs());
        let available = open.saturating_sub(self.taking_off(&symbol, side));
        if available <= Decimal::ZERO {
            return Self::blocked(CLOSE_PENDING);
        }
        let quantity = match amount {
            CloseAmount::All => available,
            CloseAmount::Partial(wanted) if wanted <= Decimal::ZERO => {
                return Self::rejected(RejectReason::QuantityNotPositive);
            }
            CloseAmount::Partial(wanted) => wanted.min(available),
        };
        let order = self.new_order(OrderIntent::market(side, quantity), OrderRole::Entry);
        match self.place(order, true) {
            Ok(()) => Vec::new(),
            Err(sentence) => Self::blocked(sentence),
        }
    }

    /// What own orders on their way may still trade on `side`, the unknown
    /// ones included: closes, and market entries against the position.
    fn taking_off(&self, symbol: &str, side: Side) -> Decimal {
        (self.orders.values())
            .filter(|own| own.live() && own.symbol == symbol && own.order.side == side)
            .filter(|own| own.closing || own.on_market())
            .fold(Decimal::ZERO, |sum, own| sum.saturating_add(own.left()))
    }

    /// Cancel own orders and close the whole net position on the symbol. While
    /// one is pending another could reverse the position, so a press then only
    /// asks for the state that settles it.
    pub fn flatten(&mut self) -> Vec<VenueEvent> {
        if let Some(sentence) = self.reach_block() {
            return Self::blocked(sentence);
        }
        let Some(symbol) = self.symbol().map(str::to_owned) else {
            return Self::blocked(UNMAPPED);
        };
        if self.flattens.contains_key(&symbol) {
            self.ask(&symbol);
            return Self::blocked(FLATTEN_PENDING);
        }
        if !self.surely_flat(&symbol) {
            self.send_flatten(&symbol);
        }
        Vec::new()
    }

    /// Nothing open by either side's account and no own order that may live.
    fn surely_flat(&self, symbol: &str) -> bool {
        let said = self.reported.as_ref();
        self.synced
            && self.booked.is_zero()
            && said.is_some_and(|said| said.net.is_zero() && !said.inferred)
            && !(self.orders.values()).any(|own| own.symbol == symbol && own.fate != Fate::Final)
    }

    fn send_flatten(&mut self, symbol: &str) {
        let request = self.take_request();
        for own in self.orders.values_mut() {
            if own.live() && own.symbol == symbol {
                own.cancel.get_or_insert(CancelReason::Flatten);
            }
        }
        self.outbox.push(HostToPluginMsg::Flatten {
            request,
            symbol: symbol.to_owned(),
        });
        let flatten = Flatten {
            request,
            sent_ms: self.clock,
            ..Flatten::default()
        };
        self.flattens.insert(symbol.to_owned(), flatten);
    }

    /// Latch the kill switch and take off everything this run may have open.
    /// With no way to the broker the sweep waits for the link: it was never
    /// sent, so sending it then repeats nothing.
    pub fn halt(&mut self) -> Vec<VenueEvent> {
        self.halted = true;
        self.halt_owed = self.reach_block().is_some();
        if !self.halt_owed {
            self.sweep();
        }
        Vec::new()
    }

    fn sweep(&mut self) {
        self.halt_owed = false;
        let live = self.orders.values().filter(|own| own.live());
        let mut symbols: BTreeSet<String> = live.map(|own| own.symbol.clone()).collect();
        symbols.extend(self.left_behind.keys().cloned());
        symbols.extend(
            (self.symbol())
                .filter(|symbol| !self.surely_flat(symbol))
                .map(str::to_owned),
        );
        for symbol in symbols {
            if !self.flattens.contains_key(&symbol) {
                self.send_flatten(&symbol);
                continue;
            }
            // Its flatten is at work and may not repeat; a cancel always may.
            let own = (self.orders.iter()).filter(|(_, own)| own.live() && own.symbol == symbol);
            let ids: Vec<OrderId> = own.map(|(id, _)| *id).collect();
            for id in ids {
                self.send_cancel(id, CancelReason::Flatten);
            }
        }
    }

    /// Clear the latch. It lives here alone, so it clears at once.
    pub fn resume(&mut self) -> Vec<VenueEvent> {
        self.halted = false;
        self.halt_owed = false;
        Vec::new()
    }

    #[must_use]
    pub fn halted(&self) -> bool {
        self.halted
    }

    /// The plugin holds no latch and writes no file: both are this side's.
    #[must_use]
    pub fn kill_bridge(&self) -> KillBridge {
        KillBridge {
            halted: self.halted,
            durable: Some(false),
            ..KillBridge::default()
        }
    }

    /// The chart's timeline is gone; the broker's account is not.
    pub fn reset(&mut self) -> Vec<VenueEvent> {
        self.mark.price = None;
        vec![self.left_open()]
    }

    fn left_open(&self) -> VenueEvent {
        VenueEvent::Notice(VenueNotice::ResetLeftOpen {
            working: self.working.len(),
            position: self.book.position().is_some(),
        })
    }

    /// Follow the chart to another symbol; nothing at the broker is touched.
    pub fn set_symbol(&mut self, chart: &str) -> Vec<VenueEvent> {
        if chart == self.chart {
            return Vec::new();
        }
        self.chart = chart.to_owned();
        self.mark = Mark::default();
        let mapped = self.config.symbols.get(chart).cloned();
        if mapped.as_ref().map(|m| m.symbol.as_str()) == self.symbol() {
            self.mapped = mapped;
            return Vec::new();
        }
        let events = vec![self.left_open()];
        self.forget_symbol_view();
        self.mapped = mapped;
        if let Some(symbol) = self.symbol().map(str::to_owned) {
            self.left_behind.remove(&symbol);
        }
        self.refresh_views();
        self.snapshots.clear();
        self.watch();
        events
    }

    /// Drop what is known of the symbol's position. Own orders stay tracked:
    /// an unknown one is not settled by looking at another chart.
    fn forget_symbol_view(&mut self) {
        if let Some(symbol) = self.symbol().map(str::to_owned)
            && !self.booked.is_zero()
        {
            self.left_behind.insert(symbol, self.booked);
        }
        self.book.set_position(None);
        self.booked = Decimal::ZERO;
        self.baselined = false;
        self.entry_guessed = false;
        self.synced = false;
        self.reported = None;
        self.last = None;
        self.foreign.clear();
        self.persisting = Persisting::default();
        self.unreconciled.clear();
        self.revision = self.revision.saturating_add(1);
    }

    // --- messages out -------------------------------------------------------

    fn take_request(&mut self) -> u64 {
        let request = self.next_request;
        self.next_request = request.saturating_add(1);
        request
    }

    /// Watch the symbol and ask for its state, on a session that can hear it.
    fn watch(&mut self) {
        if self.execution.is_none() {
            return;
        }
        if let Some(symbol) = self.symbol().map(str::to_owned) {
            self.outbox.push(HostToPluginMsg::ExecWatch {
                symbol: symbol.clone(),
            });
            self.ask(&symbol);
        }
    }

    /// Ask for a snapshot: a read, repeated freely.
    fn ask(&mut self, symbol: &str) {
        if self.execution.is_none() {
            return;
        }
        let request = self.take_request();
        self.snapshots.insert(request);
        self.asked_ms = self.clock;
        self.outbox.push(HostToPluginMsg::ExecSnapshotRequest {
            request,
            symbol: symbol.to_owned(),
        });
    }

    /// Messages waiting for the link, oldest first.
    pub fn take_outbox(&mut self) -> Vec<HostToPluginMsg> {
        std::mem::take(&mut self.outbox)
    }

    // --- time ---------------------------------------------------------------

    /// The time alone, before waiting messages are read. Judges nothing, and
    /// only [`Self::on_clock`] starts the clock.
    pub fn tell_time(&mut self, now_ms: i64) {
        if self.clock.is_some() {
            self.clock = Some(now_ms);
        }
    }

    /// The time, once a frame, after waiting messages were read: what has gone
    /// unanswered too long is called unknown, a silent session lost, and an
    /// unsettled state asked for again. Nothing that creates an order leaves.
    pub fn on_clock(&mut self, now_ms: i64) -> Vec<VenueEvent> {
        self.clock = Some(now_ms);
        let mut events = Vec::new();
        if self.gone_silent(now_ms) {
            self.stale = true;
            self.lose_session(&mut events);
            return events;
        }
        let late = |sent: Option<i64>| {
            sent.is_none_or(|sent| now_ms.saturating_sub(sent) >= UNANSWERED_MS)
        };
        let unanswered: Vec<OrderId> = (self.orders.iter())
            .filter(|(_, own)| own.fate == Fate::Sent && late(own.sent_ms))
            .map(|(id, _)| *id)
            .collect();
        for id in unanswered {
            self.mark_unknown(id, &mut events);
        }
        let expired: Vec<u64> = (self.requests.iter())
            .filter(|(_, request)| late(request.sent_ms))
            .map(|(number, _)| *number)
            .collect();
        for number in expired {
            self.abandon_request(number, &mut events);
        }
        let judged_from = self.next_request;
        for flatten in self.flattens.values_mut() {
            if flatten.judged_from.is_none() && late(flatten.sent_ms) {
                flatten.judged_from = Some(judged_from);
                let lost = VenueNotice::OutcomeUnknown { id: None };
                events.push(VenueEvent::Notice(lost));
            }
        }
        self.ask_again(now_ms);
        events
    }

    fn gone_silent(&mut self, now_ms: i64) -> bool {
        let heard = std::mem::take(&mut self.heard);
        if self.execution.is_none() || self.stale {
            self.alive_at = None;
            return false;
        }
        let alive_at = match self.alive_at {
            Some(at) if !heard => at,
            _ => now_ms,
        };
        self.alive_at = Some(alive_at);
        now_ms.saturating_sub(alive_at) >= STALE_AFTER_MS
    }

    /// Ask again for every symbol whose state is not settled.
    fn ask_again(&mut self, now_ms: i64) {
        let waited = |at: i64| now_ms.saturating_sub(at) >= SNAPSHOT_EVERY_MS;
        if self.reach_block().is_some() || !self.asked_ms.is_none_or(waited) {
            return;
        }
        let unknown = self.orders.values().filter(|o| o.fate == Fate::Unknown);
        let mut symbols: BTreeSet<String> = unknown.map(|own| own.symbol.clone()).collect();
        symbols.extend(self.flattens.keys().cloned());
        let settled = self.synced && !self.disagrees() && self.unreconciled.is_empty();
        symbols.extend(self.symbol().filter(|_| !settled).map(str::to_owned));
        for symbol in symbols {
            self.ask(&symbol);
        }
    }

    /// The plugin's net position is not the one the book explains.
    fn disagrees(&self) -> bool {
        (self.reported.as_ref()).is_some_and(|said| said.net != self.booked)
    }

    // --- the market ---------------------------------------------------------

    pub fn seed(&mut self, trade: &Trade) {
        self.mark = Mark {
            price: Some(trade.price),
            ms: trade.timestamp_ms,
            agg_id: trade.agg_id,
        };
        if self.entry_guessed
            && let Some(open) = self.book.position_mut()
            && open.avg_price.is_zero()
        {
            // Opened before any price was known: the first one is the guess.
            open.avg_price = trade.price;
            (open.low_price, open.high_price) = (trade.price, trade.price);
        }
        self.book.observe(trade.price);
    }

    // --- reads --------------------------------------------------------------

    /// The execution symbol the chart maps to.
    #[must_use]
    pub fn symbol(&self) -> Option<&str> {
        self.mapped.as_ref().map(|mapped| mapped.symbol.as_str())
    }

    /// Rebuild the two views of `orders` the port lends out.
    fn refresh_views(&mut self) {
        self.working.clear();
        self.entries.clear();
        let symbol = self.mapped.as_ref().map(|mapped| &mapped.symbol);
        for own in self.orders.values() {
            if !own.live() || Some(&own.symbol) != symbol {
                continue;
            }
            let order = Order {
                quantity: own.left(),
                ..own.order.clone()
            };
            match (own.on_market(), own.closing) {
                (false, _) => self.working.push(order),
                (true, false) => self.entries.push(order),
                (true, true) => {}
            }
        }
    }

    #[must_use]
    pub fn mark_price(&self) -> Option<Decimal> {
        self.mark.price
    }

    #[must_use]
    pub fn mark_timestamp_ms(&self) -> Option<i64> {
        self.mark.price.map(|_| self.mark.ms)
    }

    #[must_use]
    pub fn book(&self) -> &Book {
        &self.book
    }

    #[must_use]
    pub fn working_orders(&self) -> &[Order] {
        &self.working
    }

    #[must_use]
    pub fn entries_in_flight(&self) -> &[Order] {
        &self.entries
    }

    /// Market entries and closes on the symbol that may still trade.
    #[must_use]
    pub fn in_flight(&self) -> usize {
        let symbol = self.symbol();
        (self.orders.values())
            .filter(|own| own.live() && own.on_market() && Some(own.symbol.as_str()) == symbol)
            .count()
    }

    #[must_use]
    pub fn account(&self) -> Option<&AccountFacts> {
        self.account.as_ref()
    }

    #[must_use]
    pub fn link_state(&self) -> LinkState {
        self.link
    }

    /// The plugin's own sentence on why it takes no entries, or on its link.
    #[must_use]
    pub fn status_line(&self) -> Option<&str> {
        match (self.gate, self.broker_up) {
            (_, Some(false)) => self.broker_sentence.as_deref(),
            (Some(EntryGate::Blocked), _) => self.gate_sentence.as_deref(),
            _ => None,
        }
    }

    #[must_use]
    pub fn foreign_orders(&self) -> usize {
        self.foreign.len()
    }

    #[must_use]
    pub fn order_ref(&self, id: OrderId) -> Option<u64> {
        self.orders.get(&id)?.venue_ref
    }

    /// Whether the broker holds this order as shown.
    #[must_use]
    pub fn is_acknowledged(&self, id: OrderId) -> bool {
        (self.orders.get(&id)).is_some_and(|own| own.fate == Fate::Working && !own.amending)
    }

    /// An answer is still due on the symbol, so the two sides may differ
    /// without disagreeing. An unknown outcome is not due: it may never come.
    fn answers_due(&self) -> bool {
        let symbol = self.symbol();
        let due = |own: &Tracked| match own.fate {
            Fate::Sent => true,
            Fate::Queued | Fate::Working => own.on_market(),
            Fate::Unknown | Fate::Dropped | Fate::Final => false,
        };
        (self.orders.values()).any(|own| Some(own.symbol.as_str()) == symbol && due(own))
    }

    /// The book against the plugin's position, and every order whose outcome
    /// is unknown, as a working order the broker may not hold.
    #[must_use]
    pub fn reconcile_report(&self) -> ReconcileReport {
        let unknown = self.orders.values().filter(|o| o.fate == Fate::Unknown);
        let orders = unknown.map(|own| Mismatch {
            symbol: own.symbol.clone(),
            ticket: Some(own.order.id.0),
            kind: MismatchKind::OrderMissing(OrderLine {
                ticket: own.order.id.0,
                side: own.order.side,
                volume: own.left(),
                price: own.order.price.unwrap_or_default(),
            }),
        });
        ReconcileReport {
            mismatches: self.unreconciled.iter().cloned().chain(orders).collect(),
            acked: Vec::new(),
            account_unread: self.position_inferred(),
            paused: self.link != LinkState::Up || !self.synced || self.answers_due(),
            revision: self.revision,
        }
    }

    /// The trader has checked what `revision` showed: the plugin's position is
    /// the book's from here, and unknown orders stop being waited for.
    ///
    /// # Errors
    ///
    /// Why the acknowledgement does not hold for what is shown now.
    pub fn ack_reconcile(&mut self, revision: u64) -> Result<(), &'static str> {
        (self.reconcile_report().ack_block(revision)).map_or(Ok(()), Err)?;
        for own in self.orders.values_mut() {
            if own.fate == Fate::Unknown {
                own.fate = Fate::Dropped;
            }
        }
        if !self.unreconciled.is_empty()
            && let Some(said) = self.reported.clone()
        {
            self.take_position(&said);
        }
        self.unreconciled.clear();
        self.persisting = Persisting::default();
        self.revision = self.revision.saturating_add(1);
        self.refresh_views();
        Ok(())
    }
}

fn wire_side(side: Side) -> wire::OrderSide {
    match side {
        Side::Buy => wire::OrderSide::Buy,
        Side::Sell => wire::OrderSide::Sell,
    }
}

/// The side that takes a net position off.
fn reducing_side(net: Decimal) -> Side {
    if net > Decimal::ZERO {
        Side::Sell
    } else {
        Side::Buy
    }
}

/// Whether two open positions are on one side.
fn same_sign(one: Decimal, other: Decimal) -> bool {
    reducing_side(one) == reducing_side(other)
}

/// A refusal in the plugin's own words.
fn refusal(text: Option<&str>, request: VenueRequest) -> RejectReason {
    let said = reconcile::clean(text);
    RejectReason::Venue {
        code: None,
        message: quantick_trading::VenueText::new(said.as_deref().unwrap_or("no reason given")),
        request: Some(request),
    }
}
