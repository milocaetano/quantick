//! The rules every broker venue keeps (`quantick_trading::conduct`), run on the
//! plugin venue over a scripted plugin.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::sync::{Arc, Mutex};

use quantick_broker_plugin::{
    ExecEvent, ExecLink, ExecSymbols, MappedSymbol, PluginVenue, PluginVenueConfig,
};
use quantick_engine::Side;
use quantick_plugin_protocol::{
    AccountName, EntryGate, FlattenCancels, HostToPluginMsg, MarginMode, OrderKind, OrderPlace,
    OrderReport, OrderRole, OrderSide, OrderStatus, PluginExecution, PluginToHostMsg,
    PositionReport, StopStyle, TradeMode,
};
use quantick_trading::conduct::{self, Desk, Place, Sent};
use quantick_trading::{
    BrokerVenue, CloseAmount, OrderIntent, TradeOrigin, TradingVenue, VenueEvent,
};
use rust_decimal::Decimal;

const LOGIN: u64 = 100_200;

/// What passes between the venue and the plugin.
#[derive(Default)]
struct Wire {
    /// The session that runs, if one does.
    session: Option<u64>,
    sent: Vec<HostToPluginMsg>,
    heard: Vec<ExecEvent>,
}

struct FakeLink(Arc<Mutex<Wire>>);

impl ExecLink for FakeLink {
    fn send(&mut self, session: u64, message: HostToPluginMsg) {
        let mut wire = self.0.lock().unwrap();
        if wire.session == Some(session) {
            wire.sent.push(message);
        }
    }

    fn poll(&mut self, out: &mut Vec<ExecEvent>) {
        out.append(&mut self.0.lock().unwrap().heard);
    }
}

/// The venue, and a plugin whose broker fills market orders at once.
struct Terminal {
    venue: PluginVenue,
    wire: Arc<Mutex<Wire>>,
    sessions: u64,
    now: i64,
    place: Place,
    /// Orders and cancels the plugin has not answered.
    orders: Vec<OrderPlace>,
    cancels: Vec<(u64, String)>,
    flattens: Vec<u64>,
    /// What rests at home, and what is open there.
    resting: Vec<OrderReport>,
    net: Decimal,
    /// The newest snapshot request.
    asked: u64,
    sent: Vec<Sent>,
}

impl Terminal {
    fn new() -> Self {
        let mapped = |symbol: &str| MappedSymbol {
            symbol: symbol.to_owned(),
            until_ms: None,
        };
        let config = PluginVenueConfig {
            run: "k7f2".to_owned(),
            symbols: ExecSymbols::from([
                ("WINFUT".to_owned(), mapped("WINZ26")),
                ("WDOFUT".to_owned(), mapped("WDOF27")),
            ]),
            treat_as_real: false,
            max_price_gap_percent: None,
        };
        let wire = Arc::new(Mutex::new(Wire::default()));
        let link = Box::new(FakeLink(Arc::clone(&wire)));
        let mut desk = Self {
            venue: PluginVenue::new(config, "WINFUT", link),
            wire,
            sessions: 0,
            now: 1_000,
            place: Place::Home,
            orders: Vec::new(),
            cancels: Vec::new(),
            flattens: Vec::new(),
            resting: Vec::new(),
            net: Decimal::ZERO,
            asked: 0,
            sent: Vec::new(),
        };
        desk.restore();
        desk
    }

    fn symbol(&self) -> &'static str {
        match self.place {
            Place::OtherSymbol => "WDOF27",
            _ => "WINZ26",
        }
    }

    fn account_name(&self) -> AccountName {
        let (login, server) = match self.place {
            Place::OtherLogin => (LOGIN + 1, "example-demo"),
            Place::OtherServer => (LOGIN, "example-other"),
            Place::Home | Place::OtherSymbol => (LOGIN, "example-demo"),
        };
        AccountName {
            login,
            server: server.to_owned(),
            trade_mode: TradeMode::Demo,
        }
    }

    fn account(&self) -> PluginToHostMsg {
        let name = self.account_name();
        PluginToHostMsg::ExecAccount {
            login: name.login,
            server: name.server,
            company: "Example Broker".to_owned(),
            trade_mode: name.trade_mode,
            margin_mode: MarginMode::Netting,
            balance: None,
            currency: "BRL".to_owned(),
        }
    }

    /// Take what was sent since the last call.
    fn note(&mut self) {
        let messages = std::mem::take(&mut self.wire.lock().unwrap().sent);
        for message in messages {
            match message {
                HostToPluginMsg::OrderPlace(order) => {
                    self.sent.push(match order.role {
                        OrderRole::Close => Sent::Close(order.quantity),
                        _ => Sent::Entry {
                            tag: order.id.clone(),
                            quantity: order.quantity,
                        },
                    });
                    self.orders.push(order);
                }
                HostToPluginMsg::OrderCancel { request, id, .. } => {
                    self.sent.push(Sent::Cancel);
                    self.cancels.push((request, id));
                }
                HostToPluginMsg::ExecSnapshotRequest { request, .. } => self.asked = request,
                HostToPluginMsg::Flatten { request, .. } => self.flattens.push(request),
                HostToPluginMsg::ExecWatch { .. } => {}
                other => panic!("{other:?} is no part of the conduct yet"),
            }
        }
    }

    /// Whatever was sent and is not answered yet never will be.
    fn drain(&mut self) {
        self.note();
        self.orders.clear();
        self.cancels.clear();
        self.flattens.clear();
    }

    fn hear(&mut self, event: ExecEvent) {
        self.wire.lock().unwrap().heard.push(event);
    }

    fn say(&mut self, message: PluginToHostMsg) {
        self.hear(ExecEvent::Message(Box::new(message)));
    }

    /// Cancel what rests and close what is open, in one order.
    fn carry_out(&mut self, request: u64) {
        for mut row in std::mem::take(&mut self.resting) {
            row.status = OrderStatus::Cancelled;
            self.say(PluginToHostMsg::OrderReport(row));
        }
        let open = std::mem::take(&mut self.net);
        if !open.is_zero() {
            let close = OrderPlace {
                account: self.account_name(),
                id: format!("flatten-{request}"),
                symbol: self.symbol().to_owned(),
                side: if open > Decimal::ZERO {
                    OrderSide::Sell
                } else {
                    OrderSide::Buy
                },
                kind: OrderKind::Market,
                role: OrderRole::Close,
                quantity: open.abs(),
                price: None,
                stop_price: None,
                stop_limit: None,
            };
            self.sent.push(Sent::Close(open.abs()));
            let mut row = report(&close, OrderStatus::Filled, open.abs());
            row.own = false;
            self.say(PluginToHostMsg::OrderReport(row));
        }
        self.say(PluginToHostMsg::FlattenResult {
            request,
            sent: true,
            orders: Vec::new(),
            reason: None,
            text: None,
        });
    }

    /// `ms` later the venue reads what the plugin said.
    fn read(&mut self, ms: i64) {
        self.now += ms;
        self.venue.clock(self.now);
        self.venue.poll();
        self.venue.tick(self.now);
        self.note();
    }
}

fn report(order: &OrderPlace, status: OrderStatus, filled: Decimal) -> OrderReport {
    OrderReport {
        id: Some(order.id.clone()),
        own: true,
        venue_ref: None,
        symbol: order.symbol.clone(),
        side: order.side,
        kind: order.kind,
        role: Some(order.role),
        status,
        quantity: order.quantity,
        filled,
        avg_price: (!filled.is_zero()).then_some(Decimal::ONE_HUNDRED),
        price: order.price,
        stop_price: None,
        triggered: None,
        reason: None,
        text: None,
    }
}

impl Desk for Terminal {
    fn venue(&mut self) -> &mut dyn BrokerVenue {
        &mut self.venue
    }

    fn answer(&mut self) {
        assert_eq!(self.place, Place::Home, "the broker fills at home only");
        self.note();
        for order in std::mem::take(&mut self.orders) {
            let row = if order.kind == OrderKind::Market {
                self.net += match order.side {
                    OrderSide::Buy => order.quantity,
                    OrderSide::Sell => -order.quantity,
                };
                report(&order, OrderStatus::Filled, order.quantity)
            } else {
                let row = report(&order, OrderStatus::Working, Decimal::ZERO);
                self.resting.push(row.clone());
                row
            };
            self.say(PluginToHostMsg::OrderReport(row));
        }
        for (request, id) in std::mem::take(&mut self.cancels) {
            self.say(PluginToHostMsg::RequestResult {
                request,
                ok: true,
                reason: None,
                text: None,
            });
            let at = (self.resting.iter()).position(|row| row.id.as_ref() == Some(&id));
            let mut row = self
                .resting
                .remove(at.expect("only a resting order is cancelled"));
            row.status = OrderStatus::Cancelled;
            self.say(PluginToHostMsg::OrderReport(row));
        }
        for request in std::mem::take(&mut self.flattens) {
            self.carry_out(request);
        }
        self.read(100);
        self.state();
    }

    fn lose_answers(&mut self) {
        for seq in 0..8 {
            self.state();
            self.say(PluginToHostMsg::Pong { seq });
            self.read(900);
        }
    }

    fn state(&mut self) {
        self.drain();
        self.venue.refresh();
        self.note();
        let home = self.place == Place::Home;
        let net = if home { self.net } else { Decimal::ZERO };
        let symbol = self.symbol().to_owned();
        self.say(PluginToHostMsg::ExecSnapshot {
            request: self.asked,
            symbol: symbol.clone(),
            orders: if home {
                self.resting.clone()
            } else {
                Vec::new()
            },
            position: PositionReport {
                symbol,
                net: Some(net),
                avg_price: (!net.is_zero()).then_some(Decimal::ONE_HUNDRED),
                inferred: false,
            },
            complete: true,
        });
        self.read(100);
    }

    fn show(&mut self, tag: &str) {
        let order = OrderPlace {
            account: self.account_name(),
            id: tag.to_owned(),
            symbol: self.symbol().to_owned(),
            side: OrderSide::Buy,
            kind: OrderKind::Limit,
            role: OrderRole::Entry,
            quantity: Decimal::ONE,
            price: Some(Decimal::ONE_HUNDRED),
            stop_price: None,
            stop_limit: None,
        };
        let row = report(&order, OrderStatus::Working, Decimal::ZERO);
        self.resting.push(row);
        self.state();
    }

    fn cut(&mut self) {
        self.drain();
        self.wire.lock().unwrap().session = None;
        self.hear(ExecEvent::Disconnected);
        self.read(100);
    }

    fn restore(&mut self) {
        self.sessions += 1;
        self.wire.lock().unwrap().session = Some(self.sessions);
        self.hear(ExecEvent::Connected {
            session: self.sessions,
            execution: PluginExecution {
                version: 1,
                venue: "Example Broker".to_owned(),
                stops: StopStyle::Limit,
                linked_exits: true,
                flatten_cancels: FlattenCancels::Own,
            },
        });
        self.say(PluginToHostMsg::ExecLink {
            up: true,
            sentence: None,
        });
        self.say(self.account());
        self.say(PluginToHostMsg::ExecStatus {
            entries: EntryGate::Allowed,
            sentence: None,
        });
        self.read(100);
        self.state();
    }

    fn go(&mut self, to: Place) {
        self.drain();
        self.place = to;
        self.say(self.account());
        let chart = match to {
            Place::OtherSymbol => "WDOFUT",
            _ => "WINFUT",
        };
        self.venue.set_symbol(chart);
        self.read(100);
        self.state();
    }

    fn sent(&mut self) -> Vec<Sent> {
        self.note();
        std::mem::take(&mut self.sent)
    }
}

#[test]
fn a_submit_sends_one_order_once() {
    conduct::a_submit_sends_one_order_once(&mut Terminal::new());
}

#[test]
fn an_order_without_an_answer_is_named_and_blocks_entries() {
    conduct::an_order_without_an_answer_is_named_and_blocks_entries(&mut Terminal::new());
}

#[test]
fn a_cancel_is_not_held_by_a_doubt() {
    conduct::a_cancel_is_not_held_by_a_doubt(&mut Terminal::new());
}

#[test]
fn a_close_and_a_flatten_are_not_held_by_a_doubt() {
    conduct::a_close_and_a_flatten_are_not_held_by_a_doubt(&mut Terminal::new());
}

#[test]
fn closes_sent_together_never_exceed_the_position() {
    conduct::closes_sent_together_never_exceed_the_position(&mut Terminal::new());
}

/// The latch is in this process only, and says so.
#[test]
fn the_kill_switch_is_forgotten_by_a_restart_and_says_so() {
    let mut desk = Terminal::new();
    desk.venue.halt();
    let bridge = desk.venue.kill_bridge();
    assert_eq!((bridge.halted, bridge.durable), (true, Some(false)));
}

#[test]
fn a_state_settles_a_doubt_only_by_showing_it() {
    conduct::a_state_settles_a_doubt_only_by_showing_it(&mut Terminal::new());
}

#[test]
fn an_acknowledgement_frees_only_the_list_it_was_shown() {
    conduct::an_acknowledgement_frees_only_the_list_it_was_shown(&mut Terminal::new());
}

#[test]
fn a_doubt_holds_only_its_own_symbol_and_account() {
    conduct::a_doubt_holds_only_its_own_symbol_and_account(&mut Terminal::new());
}

/// An account with nothing open may be left; one that is only inferred to be so not.
#[test]
fn a_position_the_plugin_infers_leaves_the_venue_busy() {
    for inferred in [false, true] {
        let mut desk = Terminal::new();
        desk.drain();
        desk.venue.refresh();
        desk.note();
        desk.say(PluginToHostMsg::ExecSnapshot {
            request: desk.asked,
            symbol: "WINZ26".to_owned(),
            orders: Vec::new(),
            position: PositionReport {
                symbol: "WINZ26".to_owned(),
                net: Some(Decimal::ZERO),
                avg_price: None,
                inferred,
            },
            complete: true,
        });
        desk.read(100);
        assert_eq!(desk.venue.is_idle(), !inferred);
    }
}

/// While another close of the venue covers all that is open, a press by hand is
/// refused, and the port says which close that is.
#[test]
fn an_exit_by_hand_beside_a_close_in_doubt_is_refused_through_the_port_too() {
    let mut desk = Terminal::new();
    desk.venue
        .submit(OrderIntent::market(Side::Buy, Decimal::TWO));
    desk.answer();
    desk.venue.close(CloseAmount::All);
    desk.lose_answers();
    desk.sent();
    let unclear = desk.venue.unclear_closes();
    assert_eq!(unclear.len(), 1);
    let hand = TradeOrigin::Trader;
    let presses = [
        desk.venue.flatten_by_hand(&hand, &unclear),
        (desk.venue).close_by_hand(&hand, CloseAmount::All, &unclear, "asked"),
    ];
    for events in presses {
        assert!(
            matches!(events.as_slice(), [VenueEvent::Rejected(_)]),
            "{events:?}"
        );
    }
    assert!(desk.sent().is_empty());
}
