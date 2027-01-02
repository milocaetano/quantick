//! A core told what a plugin would say, and the plugin's messages in short.
//! [`Rig`] fails any test in which an order id leaves twice.

use std::collections::BTreeSet;

use quantick_broker_plugin::machine::WAIT_MS;
use quantick_broker_plugin::{ExecEvent, ExecSymbols, MappedSymbol, PluginCore, PluginVenueConfig};
use quantick_plugin_protocol::{
    AccountName, EntryGate, FlattenCancels, HostToPluginMsg, MarginMode, OrderKind, OrderPlace,
    OrderReport, OrderRole, OrderSide, OrderStatus, PluginDataMode, PluginExecution,
    PluginToHostMsg, PositionReport, ProtectPlace, RefusalReason, StopStyle, TradeMode,
};
use quantick_trading::fake::print_at;
use quantick_trading::reconcile::MismatchKind;
use quantick_trading::{OrderId, OrderIntent, RejectReason, VenueEvent, VenueNotice};
use rust_decimal::Decimal;

/// The chart's symbol, and what it trades as.
pub const CHART: &str = "WINFUT";
pub const SYMBOL: &str = "WINZ26";
/// A second chart, on another contract.
pub const OTHER_CHART: &str = "WDOFUT";
pub const OTHER: &str = "WDOF27";
pub const PRICE: i64 = 168_000;
pub const LOGIN: u64 = 100_200;
/// How far a stop's limit is from its price, in steps.
pub const OFFSET: u32 = 40;

pub fn dec(value: i64) -> Decimal {
    Decimal::from(value)
}

pub fn config() -> PluginVenueConfig {
    let mapped = |symbol: &str| MappedSymbol {
        symbol: symbol.to_owned(),
        until_ms: None,
    };
    PluginVenueConfig {
        run: "k7f2".to_owned(),
        symbols: ExecSymbols::from([
            (CHART.to_owned(), mapped(SYMBOL)),
            (OTHER_CHART.to_owned(), mapped(OTHER)),
        ]),
        treat_as_real: false,
        allow_real_account: false,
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

/// What a message for that account names.
pub fn account_name(login: u64) -> AccountName {
    AccountName {
        login,
        server: "example-demo".to_owned(),
        trade_mode: TradeMode::Demo,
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
        day_open: None,
        valid_from_ms: None,
        valid_until_ms: None,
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

/// The state of an order the venue sent; its fills are all at [`PRICE`].
pub fn report(sent: &OrderPlace, status: OrderStatus, filled: i64) -> OrderReport {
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
        avg_price: (filled != 0).then(|| dec(PRICE)),
        price: sent.price,
        stop_price: None,
        triggered: None,
        reason: None,
        text: None,
    }
}

/// The ids of a set, the stop's first.
pub fn ids_of(set: &ProtectPlace) -> Vec<String> {
    [&set.stop_id, &set.target_id]
        .into_iter()
        .flatten()
        .cloned()
        .collect()
}

pub struct Rig {
    pub core: PluginCore,
    /// Everything sent, oldest first, each with its session.
    pub log: Vec<(u64, HostToPluginMsg)>,
    pub now_ms: i64,
    /// What the next session declares.
    pub execution: PluginExecution,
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
            core: PluginCore::new(config, CHART).with_stop_offset(OFFSET),
            log: Vec::new(),
            now_ms: 0,
            execution: execution(),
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
            execution: self.execution.clone(),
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
        self.pump();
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
        self.pump();
        events
    }

    /// [`WAIT_MS`] later, with a plugin that is still there: all that was said meanwhile.
    pub fn wait_out(&mut self) -> Vec<VenueEvent> {
        let mut events = self.say(PluginToHostMsg::Pong { seq: 0 });
        events.extend(self.after(WAIT_MS - 1));
        events.extend(self.say(PluginToHostMsg::Pong { seq: 0 }));
        events.extend(self.after(1));
        events
    }

    /// Read what was sent, holding the one rule above all others.
    fn pump(&mut self) {
        self.log.extend(self.core.take_outbox());
        let mut ids = BTreeSet::new();
        for order in self.placed() {
            assert!(ids.insert(order.id.clone()), "{} left twice", order.id);
        }
        for id in self.sets().into_iter().flat_map(|set| ids_of(&set)) {
            assert!(ids.insert(id.clone()), "{id} left twice");
        }
        let mut requests = BTreeSet::new();
        for (request, ..) in self.flattens() {
            assert!(requests.insert(request), "flatten {request} left twice");
        }
    }

    /// Every order that ever left.
    pub fn placed(&self) -> Vec<OrderPlace> {
        let order = |(_, message): &(u64, HostToPluginMsg)| match message {
            HostToPluginMsg::OrderPlace(order) => Some(order.clone()),
            _ => None,
        };
        self.log.iter().filter_map(order).collect()
    }

    /// Every protective set that ever left.
    pub fn sets(&self) -> Vec<ProtectPlace> {
        let set = |(_, message): &(u64, HostToPluginMsg)| match message {
            HostToPluginMsg::ProtectPlace(set) => Some(set.clone()),
            _ => None,
        };
        self.log.iter().filter_map(set).collect()
    }

    /// The request and the order of every cancel that ever left.
    pub fn cancels(&self) -> Vec<(u64, String)> {
        let cancel = |(_, message): &(u64, HostToPluginMsg)| match message {
            HostToPluginMsg::OrderCancel { request, id, .. } => Some((*request, id.clone())),
            _ => None,
        };
        self.log.iter().filter_map(cancel).collect()
    }

    /// Every change that ever left: its request, its order, and the price, the stop and
    /// the stop's limit it carries.
    pub fn amends(&self) -> Vec<(u64, String, [Option<Decimal>; 3])> {
        let amend = |(_, message): &(u64, HostToPluginMsg)| match message {
            HostToPluginMsg::OrderAmend {
                request,
                id,
                price,
                stop_price,
                stop_limit,
                ..
            } => Some((*request, id.clone(), [*price, *stop_price, *stop_limit])),
            _ => None,
        };
        self.log.iter().filter_map(amend).collect()
    }

    /// The answer to a change or a cancel.
    pub fn result(&mut self, request: u64, refused: Option<&str>) -> Vec<VenueEvent> {
        self.say(PluginToHostMsg::RequestResult {
            request,
            ok: refused.is_none(),
            reason: None,
            text: refused.map(str::to_owned),
        })
    }

    /// Every flatten that ever left: its number, account and symbol.
    pub fn flattens(&self) -> Vec<(u64, AccountName, String)> {
        let flatten = |(_, message): &(u64, HostToPluginMsg)| match message {
            HostToPluginMsg::Flatten {
                account,
                request,
                symbol,
            } => Some((*request, account.clone(), symbol.clone())),
            _ => None,
        };
        self.log.iter().filter_map(flatten).collect()
    }

    /// Press something and carry what that sent.
    pub fn press(
        &mut self,
        act: impl FnOnce(&mut PluginCore) -> Vec<VenueEvent>,
    ) -> Vec<VenueEvent> {
        let events = act(&mut self.core);
        self.pump();
        events
    }

    /// The answer to a flatten, as a broker gives it that did what was asked.
    pub fn flattened(&mut self, request: u64) -> Vec<VenueEvent> {
        self.flatten_answer(request, true, &[], None, None)
    }

    pub fn flatten_answer(
        &mut self,
        request: u64,
        sent: bool,
        orders: &[OrderReport],
        reason: Option<RefusalReason>,
        text: Option<&str>,
    ) -> Vec<VenueEvent> {
        self.say(PluginToHostMsg::FlattenResult {
            request,
            sent,
            orders: orders.to_vec(),
            reason,
            text: text.map(str::to_owned),
        })
    }

    /// Submit: the order's id here, and the one message sent for it.
    pub fn submit(&mut self, intent: OrderIntent) -> (OrderId, OrderPlace) {
        let before = self.placed().len();
        let events = self.core.submit(intent);
        self.pump();
        let [VenueEvent::Placed(order)] = events.as_slice() else {
            panic!("not placed: {events:?}");
        };
        let placed = self.placed();
        assert_eq!(placed.len(), before + 1, "one message for one order");
        (order.id, placed.last().unwrap().clone())
    }

    pub fn cancel(&mut self, id: OrderId) -> Vec<VenueEvent> {
        let events = self.core.cancel(id);
        self.pump();
        events
    }

    pub fn order(&mut self, report: OrderReport) -> Vec<VenueEvent> {
        self.say(PluginToHostMsg::OrderReport(report))
    }

    /// The ids of the orders in doubt here.
    pub fn in_doubt(&self) -> Vec<String> {
        let listed = self.core.reconcile_report().mismatches;
        let tag = |kind| match kind {
            MismatchKind::OrderInDoubt { tag, .. } => Some(tag),
            _ => None,
        };
        (listed.into_iter())
            .filter_map(|line| tag(line.kind))
            .collect()
    }

    /// What the report says of each exit not carried out.
    pub fn unsent(&self) -> Vec<String> {
        let listed = self.core.reconcile_report().mismatches;
        let said = |kind| match kind {
            MismatchKind::ExitUnsent { said, .. } => Some(said),
            _ => None,
        };
        (listed.into_iter())
            .filter_map(|line| said(line.kind))
            .collect()
    }

    pub fn acknowledge(&mut self) {
        let shown = self.core.reconcile_report().revision;
        assert_eq!(self.core.ack_doubts(shown), Ok(()));
    }

    /// The link drops, comes back `ms` later, and says all but its snapshot.
    pub fn reconnect(&mut self, ms: i64, login: u64) {
        self.hear(ExecEvent::Disconnected);
        self.after(ms);
        self.connect(login);
    }

    /// The numbers of the snapshot requests sent so far.
    pub fn asked(&self) -> Vec<u64> {
        let mut all = self.asked_for(SYMBOL);
        all.extend(self.asked_for(OTHER));
        all.sort_unstable();
        all
    }

    pub fn asked_for(&self, contract: &str) -> Vec<u64> {
        let number = |(_, message): &(u64, HostToPluginMsg)| match message {
            HostToPluginMsg::ExecSnapshotRequest { request, symbol } if symbol == contract => {
                Some(*request)
            }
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
        let asked = self.asked_for(SYMBOL);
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

    /// The same with these orders in it.
    pub fn next_snapshot_of(&mut self, rows: &[OrderReport], net: i64) -> Vec<VenueEvent> {
        self.after(1_000);
        self.answer(rows, position(net), true)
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

/// The closing order `id` of a flatten, which sells `quantity` at [`PRICE`].
pub fn closing(id: &str, status: OrderStatus, quantity: i64, filled: i64) -> OrderReport {
    OrderReport {
        id: Some(id.to_owned()),
        own: false,
        kind: OrderKind::Market,
        role: Some(OrderRole::Close),
        status,
        quantity: dec(quantity),
        filled: dec(filled),
        avg_price: (filled != 0).then(|| dec(PRICE)),
        price: None,
        ..foreign("998879", status)
    }
}

/// What was said in passing of an exit that goes out or waits.
pub fn exits_said(events: &[VenueEvent]) -> Vec<&VenueNotice> {
    let said = events.iter().filter_map(|event| match event {
        VenueEvent::Notice(
            notice @ (VenueNotice::ExitWaits
            | VenueNotice::SecondClose
            | VenueNotice::CloseWhileChanging),
        ) => Some(notice),
        _ => None,
    });
    said.collect()
}

pub fn blocked(events: &[VenueEvent]) -> Option<&'static str> {
    match events {
        [VenueEvent::Rejected(RejectReason::Blocked(sentence))] => Some(sentence),
        _ => None,
    }
}

pub fn said(events: &[VenueEvent], wanted: fn(&VenueNotice) -> bool) -> usize {
    let notices = events.iter().filter_map(|event| match event {
        VenueEvent::Notice(notice) => Some(notice),
        _ => None,
    });
    notices.filter(|notice| wanted(notice)).count()
}
