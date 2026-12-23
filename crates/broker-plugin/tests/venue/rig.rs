//! A venue on a fake plugin, and the plugin's messages in short.

use std::collections::BTreeSet;

use quantick_broker_plugin::fake::{FakePlugin, FakePluginHandle};
use quantick_broker_plugin::{ExecSymbols, MappedSymbol, PluginVenue, PluginVenueConfig};
use quantick_engine::Side;
use quantick_plugin_protocol::{
    EntryGate, FlattenCancels, HostToPluginMsg, MarginMode, OrderKind, OrderPlace, OrderReport,
    OrderRole, OrderSide, OrderStatus, PluginDataMode, PluginExecution, PluginToHostMsg,
    PositionReport, StopStyle, TradeMode,
};
use quantick_trading::fake::print_at;
use quantick_trading::{
    BrokerVenue, LinkState, OrderIntent, RejectReason, TradingVenue, VenueEvent, VenueNotice,
};
use rust_decimal::Decimal;

/// The chart's symbol, and what it trades as.
pub const CHART: &str = "WINFUT";
pub const SYMBOL: &str = "WINZ26";
/// A second chart, on another contract.
pub const OTHER_CHART: &str = "WDOFUT";
pub const OTHER: &str = "WDOF27";
pub const PRICE: i64 = 168_000;

pub fn dec(value: i64) -> Decimal {
    Decimal::from(value)
}

pub fn config() -> PluginVenueConfig {
    let mapped = |symbol: &str| MappedSymbol {
        symbol: symbol.to_owned(),
        tick: dec(5),
        until_ms: None,
    };
    PluginVenueConfig {
        run: "k7f2".to_owned(),
        symbols: ExecSymbols::from([
            (CHART.to_owned(), mapped(SYMBOL)),
            (OTHER_CHART.to_owned(), mapped(OTHER)),
        ]),
        treat_as_real: true,
        max_price_gap_percent: None,
        stop_limit_offset_ticks: 10,
    }
}

pub fn execution(stops: StopStyle) -> PluginExecution {
    PluginExecution {
        version: 1,
        venue: "Example Broker".to_owned(),
        stops,
        linked_exits: true,
        flatten_cancels: FlattenCancels::Own,
    }
}

pub fn account(login: u64, margin_mode: MarginMode) -> PluginToHostMsg {
    PluginToHostMsg::ExecAccount {
        login,
        server: "example-server".to_owned(),
        company: "Example Broker".to_owned(),
        trade_mode: TradeMode::Demo,
        margin_mode,
        balance: Some(dec(10_000)),
        currency: "BRL".to_owned(),
    }
}

pub fn gate(entries: EntryGate, sentence: Option<&str>) -> PluginToHostMsg {
    PluginToHostMsg::ExecStatus {
        entries,
        sentence: sentence.map(str::to_owned),
    }
}

pub fn quote(last: i64) -> PluginToHostMsg {
    PluginToHostMsg::QuoteReference {
        symbol: SYMBOL.to_owned(),
        timestamp_ms: 0,
        prev_close: None,
        open: None,
        high: None,
        low: None,
        last: Some(dec(last)),
        tick_size: None,
        data_mode: PluginDataMode::default(),
    }
}

/// `net` of the symbol, opened at [`PRICE`].
pub fn position(net: i64) -> PositionReport {
    PositionReport {
        symbol: SYMBOL.to_owned(),
        net: dec(net),
        avg_price: (net != 0).then(|| dec(PRICE)),
        inferred: false,
    }
}

/// The state of an order the venue sent; fills are all at `price`.
pub fn report(sent: &OrderPlace, status: OrderStatus, filled: i64, price: i64) -> OrderReport {
    OrderReport {
        id: Some(sent.id.clone()),
        own: true,
        venue_ref: Some("998876".to_owned()),
        symbol: sent.symbol.clone(),
        side: sent.side,
        kind: sent.kind,
        role: Some(sent.role),
        status,
        quantity: sent.quantity,
        filled: dec(filled),
        avg_price: (filled != 0).then(|| dec(price)),
        price: sent.price,
        stop_price: sent.stop_price,
        triggered: None,
        text: None,
    }
}

/// An order the plugin did not get from the core.
pub fn foreign(role: Option<OrderRole>, status: OrderStatus, filled: i64) -> OrderReport {
    OrderReport {
        id: None,
        own: false,
        venue_ref: Some("5550".to_owned()),
        symbol: SYMBOL.to_owned(),
        side: OrderSide::Sell,
        kind: OrderKind::Limit,
        role,
        status,
        quantity: dec(2),
        filled: dec(filled),
        avg_price: (filled != 0).then(|| dec(PRICE)),
        price: None,
        stop_price: None,
        triggered: None,
        text: None,
    }
}

pub struct Rig {
    pub venue: PluginVenue,
    pub plugin: FakePluginHandle,
    /// Everything ever sent, oldest first.
    pub log: Vec<HostToPluginMsg>,
    seen: usize,
    pub now_ms: i64,
}

impl Rig {
    /// Connected and flat, every gate open, at 1,000 ms.
    pub fn ready() -> Self {
        Self::open(config(), &[], 0)
    }

    /// Connected with `rows` and `net` in the first snapshot.
    pub fn open(config: PluginVenueConfig, rows: &[OrderReport], net: i64) -> Self {
        let mut rig = Self::unconnected(config);
        rig.connect();
        rig.snapshot(rows, net);
        rig
    }

    pub fn unconnected(config: PluginVenueConfig) -> Self {
        let (link, plugin) = FakePlugin::new();
        let mut rig = Self {
            venue: PluginVenue::new(config, CHART, Box::new(link)),
            plugin,
            log: Vec::new(),
            seen: 0,
            now_ms: 0,
        };
        rig.venue.seed(&print_at(1, dec(PRICE), 500));
        rig.after(1_000);
        rig
    }

    /// A session starts and says all but its snapshot.
    pub fn connect(&mut self) -> Vec<VenueEvent> {
        self.plugin.connect(execution(StopStyle::Limit));
        self.plugin.say(PluginToHostMsg::ExecLink {
            up: true,
            sentence: None,
        });
        self.plugin.say(account(100_200, MarginMode::Netting));
        self.say(gate(EntryGate::Allowed, None))
    }

    /// The plugin says `message` and the venue hears it.
    pub fn say(&mut self, message: PluginToHostMsg) -> Vec<VenueEvent> {
        self.plugin.say(message);
        self.poll()
    }

    pub fn poll(&mut self) -> Vec<VenueEvent> {
        let events = self.venue.poll();
        self.pump();
        events
    }

    /// `ms` later: one frame with nothing heard.
    pub fn after(&mut self, ms: i64) -> Vec<VenueEvent> {
        self.now_ms += ms;
        let events = self.venue.tick(self.now_ms);
        self.pump();
        events
    }

    /// Read what was sent, holding the one rule above all others.
    fn pump(&mut self) {
        self.log.extend(self.plugin.take_sent());
        let mut ids = BTreeSet::new();
        for message in &self.log {
            let id = match message {
                HostToPluginMsg::OrderPlace(order) => order.id.clone(),
                HostToPluginMsg::Flatten { request, .. } => format!("flatten {request}"),
                _ => continue,
            };
            assert!(ids.insert(id.clone()), "{id} left twice");
        }
    }

    /// What was sent since the last call.
    pub fn sent(&mut self) -> Vec<HostToPluginMsg> {
        self.pump();
        let fresh = self.log[self.seen..].to_vec();
        self.seen = self.log.len();
        fresh
    }

    /// The orders sent since the last call.
    pub fn placed(&mut self) -> Vec<OrderPlace> {
        let orders = self.sent().into_iter().filter_map(|message| match message {
            HostToPluginMsg::OrderPlace(order) => Some(order),
            _ => None,
        });
        orders.collect()
    }

    pub fn flattens(&mut self) -> usize {
        self.pump();
        let flatten = |m: &&HostToPluginMsg| matches!(m, HostToPluginMsg::Flatten { .. });
        self.log.iter().filter(flatten).count()
    }

    /// Submit and return the one order sent.
    pub fn submit(&mut self, intent: OrderIntent) -> OrderPlace {
        self.sent();
        let events = self.venue.submit(intent);
        assert!(
            matches!(events.as_slice(), [VenueEvent::Placed(_)]),
            "{events:?}"
        );
        self.placed().pop().expect("one order sent")
    }

    pub fn order(&mut self, report: OrderReport) -> Vec<VenueEvent> {
        self.say(PluginToHostMsg::OrderReport(report))
    }

    pub fn moved_to(&mut self, net: i64) -> Vec<VenueEvent> {
        self.say(PluginToHostMsg::PositionReport(position(net)))
    }

    pub fn result(&mut self, request: u64, ok: bool) -> Vec<VenueEvent> {
        let text = (!ok).then(|| "Not possible now.".to_owned());
        self.say(PluginToHostMsg::RequestResult { request, ok, text })
    }

    /// The number of the last message that carried one.
    pub fn last_request(&mut self) -> u64 {
        self.pump();
        let number = |message: &HostToPluginMsg| match message {
            HostToPluginMsg::OrderAmend { request, .. }
            | HostToPluginMsg::OrderCancel { request, .. }
            | HostToPluginMsg::Flatten { request, .. } => Some(*request),
            _ => None,
        };
        self.log.iter().rev().find_map(number).expect("a request")
    }

    /// Answer the newest snapshot request, completely.
    pub fn snapshot(&mut self, rows: &[OrderReport], net: i64) -> Vec<VenueEvent> {
        self.answer(rows, position(net), true)
    }

    pub fn answer(
        &mut self,
        rows: &[OrderReport],
        position: PositionReport,
        complete: bool,
    ) -> Vec<VenueEvent> {
        self.pump();
        let asked = self.log.iter().rev().find_map(|message| match message {
            HostToPluginMsg::ExecSnapshotRequest { request, symbol } => {
                Some((*request, symbol.clone()))
            }
            _ => None,
        });
        let (request, symbol) = asked.expect("a snapshot was asked for");
        self.say(PluginToHostMsg::ExecSnapshot {
            request,
            symbol,
            orders: rows.to_vec(),
            position,
            complete,
        })
    }

    /// Wait until the venue asks again, and answer that.
    pub fn next_snapshot(&mut self, rows: &[OrderReport], net: i64) -> Vec<VenueEvent> {
        self.after(2_000);
        self.snapshot(rows, net)
    }

    /// Long `quantity` by a filled market entry both sides agree on.
    pub fn long(quantity: i64) -> Self {
        let mut rig = Self::ready();
        let entry = rig.submit(OrderIntent::market(Side::Buy, dec(quantity)));
        rig.order(report(&entry, OrderStatus::Filled, quantity, PRICE));
        rig.moved_to(quantity);
        rig.sent();
        rig
    }

    pub fn net(&self) -> i64 {
        let open = self.venue.position();
        let signed = open.map_or(Decimal::ZERO, |open| match open.side {
            Side::Buy => open.quantity,
            Side::Sell => -open.quantity,
        });
        i64::try_from(signed).expect("a whole number")
    }

    /// The session drops and a new one starts, up to its snapshot.
    pub fn reconnect(&mut self) -> Vec<VenueEvent> {
        self.plugin.disconnect();
        let mut events = self.poll();
        assert_eq!(self.venue.link_state(), LinkState::Lost);
        events.extend(self.connect());
        events
    }
}

pub fn blocked(sentence: &'static str) -> Vec<VenueEvent> {
    vec![VenueEvent::Rejected(RejectReason::Blocked(sentence))]
}

/// How many outcomes were called unknown.
pub fn unknowns(events: &[VenueEvent]) -> usize {
    let unknown =
        |e: &&VenueEvent| matches!(e, VenueEvent::Notice(VenueNotice::OutcomeUnknown { .. }));
    events.iter().filter(unknown).count()
}

pub fn fills(events: &[VenueEvent]) -> usize {
    let filled = |e: &&VenueEvent| matches!(e, VenueEvent::Filled(_));
    events.iter().filter(filled).count()
}

/// The reasons of the closes nothing here explains.
pub fn unattributed(events: &[VenueEvent]) -> Vec<String> {
    let reason = |event: &VenueEvent| match event {
        VenueEvent::Notice(VenueNotice::UnattributedClose { reason, .. }) => Some(reason.clone()),
        _ => None,
    };
    events.iter().filter_map(reason).collect()
}
