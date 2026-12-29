//! A core told what a plugin would say, and the plugin's messages in short.

use quantick_broker_plugin::{ExecEvent, ExecSymbols, MappedSymbol, PluginCore, PluginVenueConfig};
use quantick_plugin_protocol::{
    EntryGate, FlattenCancels, HostToPluginMsg, MarginMode, OrderKind, OrderReport, OrderSide,
    OrderStatus, PluginDataMode, PluginExecution, PluginToHostMsg, PositionReport, StopStyle,
    TradeMode,
};
use quantick_trading::fake::print_at;
use quantick_trading::{VenueEvent, VenueNotice};
use rust_decimal::Decimal;

/// The chart's symbol, and what it trades as.
pub const CHART: &str = "WINFUT";
pub const SYMBOL: &str = "WINZ26";
/// A second chart, on another contract.
pub const OTHER_CHART: &str = "WDOFUT";
pub const OTHER: &str = "WDOF27";
pub const PRICE: i64 = 168_000;
pub const LOGIN: u64 = 100_200;

pub fn dec(value: i64) -> Decimal {
    Decimal::from(value)
}

pub fn config() -> PluginVenueConfig {
    let mapped = |symbol: &str| MappedSymbol {
        symbol: symbol.to_owned(),
        until_ms: None,
    };
    PluginVenueConfig {
        symbols: ExecSymbols::from([
            (CHART.to_owned(), mapped(SYMBOL)),
            (OTHER_CHART.to_owned(), mapped(OTHER)),
        ]),
        treat_as_real: false,
        max_price_gap_percent: None,
    }
}

pub fn execution() -> PluginExecution {
    PluginExecution {
        version: 1,
        venue: "Example Broker".to_owned(),
        stops: StopStyle::Limit,
        linked_exits: true,
        flatten_cancels: FlattenCancels::Own,
    }
}

pub fn account_of(
    login: u64,
    server: &str,
    trade_mode: TradeMode,
    margin_mode: MarginMode,
) -> PluginToHostMsg {
    PluginToHostMsg::ExecAccount {
        login,
        server: server.to_owned(),
        company: "Example Broker".to_owned(),
        trade_mode,
        margin_mode,
        balance: Some(dec(10_000)),
        currency: "BRL".to_owned(),
    }
}

/// A demo account that nets.
pub fn account(login: u64) -> PluginToHostMsg {
    account_of(login, "example-demo", TradeMode::Demo, MarginMode::Netting)
}

pub fn broker_link(up: bool) -> PluginToHostMsg {
    PluginToHostMsg::ExecLink { up, sentence: None }
}

pub fn gate(entries: EntryGate) -> PluginToHostMsg {
    PluginToHostMsg::ExecStatus {
        entries,
        sentence: None,
    }
}

pub fn quote(symbol: &str, last: i64) -> PluginToHostMsg {
    PluginToHostMsg::QuoteReference {
        symbol: symbol.to_owned(),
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

/// `net` of `symbol`, opened at [`PRICE`].
pub fn position_on(symbol: &str, net: i64) -> PositionReport {
    PositionReport {
        symbol: symbol.to_owned(),
        net: Some(dec(net)),
        avg_price: (net != 0).then(|| dec(PRICE)),
        inferred: false,
    }
}

pub fn position(net: i64) -> PositionReport {
    position_on(SYMBOL, net)
}

/// The plugin does not know the position.
pub fn no_net() -> PositionReport {
    PositionReport {
        symbol: SYMBOL.to_owned(),
        net: None,
        avg_price: None,
        inferred: true,
    }
}

/// A line of this `type` that nobody could read further.
pub fn refused(kind: Option<&str>) -> ExecEvent {
    ExecEvent::Refused {
        kind: kind.map(str::to_owned),
    }
}

/// An order somebody else placed.
pub fn foreign(venue_ref: &str, status: OrderStatus) -> OrderReport {
    OrderReport {
        id: None,
        own: false,
        venue_ref: Some(venue_ref.to_owned()),
        symbol: SYMBOL.to_owned(),
        side: OrderSide::Sell,
        kind: OrderKind::Limit,
        role: None,
        status,
        quantity: dec(2),
        filled: dec(0),
        avg_price: None,
        price: Some(dec(PRICE)),
        stop_price: None,
        triggered: None,
        reason: None,
        text: None,
    }
}

pub struct Rig {
    pub core: PluginCore,
    /// Everything sent, oldest first, each with its session.
    pub log: Vec<(u64, HostToPluginMsg)>,
    pub now_ms: i64,
    session: u64,
}

impl Rig {
    /// Connected and flat, every gate open, at 1,000 ms.
    pub fn ready() -> Self {
        Self::open(config(), 0)
    }

    /// Connected, with `net` in the first snapshot.
    pub fn open(config: PluginVenueConfig, net: i64) -> Self {
        let mut rig = Self::unconnected(config);
        rig.connect(LOGIN);
        rig.snapshot(net);
        rig
    }

    pub fn unconnected(config: PluginVenueConfig) -> Self {
        let mut rig = Self {
            core: PluginCore::new(config, CHART),
            log: Vec::new(),
            now_ms: 0,
            session: 0,
        };
        rig.after(1_000);
        rig.core.seed(&print_at(1, dec(PRICE), 1_000));
        rig
    }

    pub fn start_session(&mut self) -> Vec<VenueEvent> {
        self.session += 1;
        self.hear(ExecEvent::Connected {
            session: self.session,
            execution: execution(),
        })
    }

    /// A session starts and says all but its snapshot.
    pub fn connect(&mut self, login: u64) -> Vec<VenueEvent> {
        let mut events = self.start_session();
        events.extend(self.say(broker_link(true)));
        events.extend(self.say(account(login)));
        events.extend(self.say(gate(EntryGate::Allowed)));
        events
    }

    pub fn hear(&mut self, event: ExecEvent) -> Vec<VenueEvent> {
        let events = self.core.on_event(event);
        self.log.extend(self.core.take_outbox());
        events
    }

    pub fn say(&mut self, message: PluginToHostMsg) -> Vec<VenueEvent> {
        self.hear(ExecEvent::Message(Box::new(message)))
    }

    /// `ms` later: one frame with nothing heard.
    pub fn after(&mut self, ms: i64) -> Vec<VenueEvent> {
        self.now_ms += ms;
        self.core.tell_time(self.now_ms);
        let events = self.core.on_clock(self.now_ms);
        self.log.extend(self.core.take_outbox());
        events
    }

    /// The numbers of the snapshot requests sent so far.
    pub fn asked(&self) -> Vec<u64> {
        let number = |(_, message): &(u64, HostToPluginMsg)| match message {
            HostToPluginMsg::ExecSnapshotRequest { request, .. } => Some(*request),
            _ => None,
        };
        self.log.iter().filter_map(number).collect()
    }

    /// Answer the newest snapshot request, completely.
    pub fn snapshot(&mut self, net: i64) -> Vec<VenueEvent> {
        self.answer(&[], position(net), true)
    }

    pub fn answer(
        &mut self,
        rows: &[OrderReport],
        position: PositionReport,
        complete: bool,
    ) -> Vec<VenueEvent> {
        let asked = self.asked();
        let request = *asked.last().expect("a snapshot was asked for");
        self.answer_to(request, SYMBOL, rows, position, complete)
    }

    pub fn answer_to(
        &mut self,
        request: u64,
        symbol: &str,
        rows: &[OrderReport],
        position: PositionReport,
        complete: bool,
    ) -> Vec<VenueEvent> {
        self.say(PluginToHostMsg::ExecSnapshot {
            request,
            symbol: symbol.to_owned(),
            orders: rows.to_vec(),
            position,
            complete,
        })
    }

    /// Wait until the venue asks again, and answer that.
    pub fn next_snapshot(&mut self, net: i64) -> Vec<VenueEvent> {
        self.after(1_000);
        self.snapshot(net)
    }

    /// The net position shown, bought positive.
    pub fn net(&self) -> Decimal {
        self.core.book().position().map_or(dec(0), |open| {
            if open.side == quantick_engine::Side::Buy {
                open.quantity
            } else {
                -open.quantity
            }
        })
    }
}

pub fn said(events: &[VenueEvent], wanted: fn(&VenueNotice) -> bool) -> usize {
    let notices = events.iter().filter_map(|event| match event {
        VenueEvent::Notice(notice) => Some(notice),
        _ => None,
    });
    notices.filter(|notice| wanted(notice)).count()
}
