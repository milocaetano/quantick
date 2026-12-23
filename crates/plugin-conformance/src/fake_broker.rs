//! An in-memory broker on loopback, for `fake-exec-plugin` to trade with.
//!
//! It outlives the plugin, as a real broker does, so a plugin restart finds its
//! orders again. It speaks the protocol's own messages, reads no rule into them
//! and carries out whatever arrives: keeping the rules is the plugin's work. A
//! new connection gets the account, every order, and `exec_status` last.

use std::io::{self, BufRead as _, BufReader, Write as _};
use std::net::{Ipv4Addr, Shutdown, TcpListener, TcpStream};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use quantick_plugin_protocol::{
    Decimal, EntryGate, FlattenCancels, HostToPluginMsg, MarginMode, OrderKind, OrderPlace,
    OrderReport, OrderRole, OrderSide, OrderStatus, PluginToHostMsg, PositionReport, ProtectPlace,
    TradeMode,
};

use crate::scenarios::{Broker, BrokerRequest, Market};

/// What the broker does with a new entry or close. A stop, and every order of a
/// protective set, rests until [`Broker::fill`] unless the answer is `Reject`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Answer {
    Fill,
    Hold,
    Reject,
}

/// How a [`FakeBroker`] starts.
#[derive(Debug, Clone, Copy)]
pub struct BrokerSetup {
    pub answer: Answer,
    pub entries: EntryGate,
    pub flatten_cancels: FlattenCancels,
}

impl Default for BrokerSetup {
    fn default() -> Self {
        Self {
            answer: Answer::Hold,
            entries: EntryGate::Allowed,
            flatten_cancels: FlattenCancels::Own,
        }
    }
}

/// The broker, serving one plugin connection at a time until dropped.
#[derive(Debug)]
pub struct FakeBroker {
    port: u16,
    book: Arc<Mutex<Book>>,
    server: Option<JoinHandle<()>>,
}

impl FakeBroker {
    /// Listen on an ephemeral loopback port.
    ///
    /// # Errors
    ///
    /// Returns an error when the port cannot be bound.
    pub fn start(setup: BrokerSetup) -> io::Result<Self> {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?;
        let port = listener.local_addr()?.port();
        let book = Arc::new(Mutex::new(Book {
            setup,
            stalled: false,
            offline: false,
            closed: false,
            peer: None,
            orders: Vec::new(),
            links: Vec::new(),
            requests: Vec::new(),
        }));
        let served = Arc::clone(&book);
        let server = thread::spawn(move || serve(&listener, &served));
        Ok(Self {
            port,
            book,
            server: Some(server),
        })
    }

    #[must_use]
    pub fn port(&self) -> u16 {
        self.port
    }

    fn book(&self) -> MutexGuard<'_, Book> {
        lock(&self.book)
    }
}

impl Drop for FakeBroker {
    fn drop(&mut self) {
        {
            let mut book = self.book();
            book.closed = true;
            book.hang_up();
        }
        // Wakes a server that waits for a connection.
        let _ = TcpStream::connect((Ipv4Addr::LOCALHOST, self.port));
        if let Some(server) = self.server.take() {
            let _ = server.join();
        }
    }
}

impl Broker for FakeBroker {
    fn market(&self) -> Market {
        Market {
            symbol: "WINZ26".to_string(),
            last: last_price(),
            tick: Decimal::from(5),
        }
    }

    fn requests_received(&mut self) -> Vec<BrokerRequest> {
        self.book().requests.clone()
    }

    fn fill(&mut self, id: &str, quantity: Decimal, price: Decimal) {
        let mut book = self.book();
        if let Some(index) = book.live(id) {
            book.fill(index, quantity, price);
        }
    }

    fn stall(&mut self, stalled: bool) {
        let mut book = self.book();
        book.stalled = stalled;
        if stalled {
            return;
        }
        for index in 0..book.orders.len() {
            if book.orders[index].status == OrderStatus::Queued {
                book.answer(index);
            }
        }
    }

    fn block_entries(&mut self) {
        let mut book = self.book();
        book.setup.entries = EntryGate::Blocked;
        book.send_entry_gate();
    }

    fn place_foreign(&mut self) {
        let market = self.market();
        let mut book = self.book();
        let venue_ref = book.next_ref();
        let order = OrderReport {
            id: None,
            own: false,
            venue_ref: Some(venue_ref),
            symbol: market.symbol,
            side: OrderSide::Buy,
            kind: OrderKind::Limit,
            role: None,
            status: OrderStatus::Working,
            quantity: Decimal::ONE,
            filled: Decimal::ZERO,
            avg_price: None,
            price: Some(market.last - market.tick * Decimal::from(50)),
            stop_price: None,
            triggered: None,
            text: None,
        };
        book.orders.push(order.clone());
        book.send(&PluginToHostMsg::OrderReport(order));
    }

    fn drop_link(&mut self) {
        let mut book = self.book();
        book.offline = true;
        book.hang_up();
    }
}

fn last_price() -> Decimal {
    Decimal::from(168_000)
}

/// The report of an order nobody has answered yet.
#[must_use]
pub fn queued(order: &OrderPlace) -> OrderReport {
    OrderReport {
        id: Some(order.id.clone()),
        own: true,
        venue_ref: None,
        symbol: order.symbol.clone(),
        side: order.side,
        kind: order.kind,
        role: Some(order.role),
        status: OrderStatus::Queued,
        quantity: order.quantity,
        filled: Decimal::ZERO,
        avg_price: None,
        price: order.price.or(order.stop_limit),
        stop_price: order.stop_price,
        triggered: None,
        text: None,
    }
}

/// The reports of a protective set nobody has answered yet, the stop first.
#[must_use]
pub fn queued_set(set: &ProtectPlace) -> Vec<OrderReport> {
    let order = |id: &String, kind, role, price, stop_price, stop_limit| {
        let mut report = queued(&OrderPlace {
            id: id.clone(),
            symbol: set.symbol.clone(),
            side: set.side,
            kind,
            role,
            quantity: set.quantity,
            price,
            stop_price,
            stop_limit,
        });
        report.triggered = (role == OrderRole::Stop).then_some(false);
        report
    };
    let stop = set.stop_id.as_ref().map(|id| {
        let (kind, role) = (OrderKind::Stop, OrderRole::Stop);
        order(id, kind, role, None, set.stop_price, set.stop_limit)
    });
    let target = set.target_id.as_ref().map(|id| {
        let (kind, role) = (OrderKind::Limit, OrderRole::Target);
        order(id, kind, role, set.target_price, None, None)
    });
    stop.into_iter().chain(target).collect()
}

fn lock(book: &Mutex<Book>) -> MutexGuard<'_, Book> {
    book.lock().unwrap_or_else(PoisonError::into_inner)
}

fn serve(listener: &TcpListener, shared: &Mutex<Book>) {
    for stream in listener.incoming() {
        let accepted = stream.and_then(|stream| Ok((stream.try_clone()?, stream)));
        {
            let mut book = lock(shared);
            if book.closed {
                return;
            }
            let Ok((_, peer)) = &accepted else { continue };
            if book.offline {
                continue;
            }
            let Ok(peer) = peer.try_clone() else { continue };
            book.greet(peer);
        }
        let Ok((reader, _peer)) = accepted else {
            continue;
        };
        for line in BufReader::new(reader).lines().map_while(Result::ok) {
            let Ok(message) = serde_json::from_str(&line) else {
                break;
            };
            lock(shared).take(message);
        }
        let mut book = lock(shared);
        book.peer = None;
        if book.closed {
            return;
        }
    }
}

#[derive(Debug)]
struct Book {
    setup: BrokerSetup,
    /// New orders are recorded and not answered.
    stalled: bool,
    /// The link is down: every connection is dropped.
    offline: bool,
    closed: bool,
    peer: Option<TcpStream>,
    orders: Vec<OrderReport>,
    /// Pairs of ids of which the fill of one cancels the other.
    links: Vec<[String; 2]>,
    requests: Vec<BrokerRequest>,
}

impl Book {
    fn greet(&mut self, peer: TcpStream) {
        let _ = peer.set_nodelay(true);
        let _ = peer.set_write_timeout(Some(Duration::from_secs(5)));
        self.peer = Some(peer);
        self.send(&PluginToHostMsg::ExecAccount {
            login: 100_200,
            server: "example-server".to_string(),
            company: "Example Broker".to_string(),
            trade_mode: TradeMode::Demo,
            margin_mode: MarginMode::Netting,
            balance: Some(Decimal::from(10_000)),
            currency: "BRL".to_string(),
        });
        for order in self.orders.clone() {
            self.send(&PluginToHostMsg::OrderReport(order));
        }
        self.send_entry_gate();
    }

    fn hang_up(&mut self) {
        if let Some(peer) = self.peer.take() {
            let _ = peer.shutdown(Shutdown::Both);
        }
    }

    /// A peer that is gone is noticed by the reader, not here.
    fn send(&mut self, message: &PluginToHostMsg) {
        if let (Some(peer), Ok(line)) = (&mut self.peer, serde_json::to_string(message)) {
            let _ = peer.write_all(format!("{line}\n").as_bytes());
        }
    }

    fn send_entry_gate(&mut self) {
        let entries = self.setup.entries;
        self.send(&PluginToHostMsg::ExecStatus {
            entries,
            sentence: (entries == EntryGate::Blocked)
                .then(|| "Order entry is not available.".to_string()),
        });
    }

    fn take(&mut self, message: HostToPluginMsg) {
        match message {
            HostToPluginMsg::ExecWatch { symbol } => self.send_position(&symbol),
            HostToPluginMsg::OrderPlace(order) => self.open(queued(&order)),
            HostToPluginMsg::ProtectPlace(set) => {
                if let (Some(stop), Some(target)) = (&set.stop_id, &set.target_id) {
                    self.links.push([stop.clone(), target.clone()]);
                }
                for order in queued_set(&set) {
                    self.open(order);
                }
            }
            HostToPluginMsg::OrderAmend {
                request,
                id,
                price,
                stop_price,
                stop_limit,
            } => {
                self.requests.push(BrokerRequest::Amend(Some(id.clone())));
                let live = self.live(&id);
                if let Some(index) = live {
                    // A venue's replace states every price, omitted ones included.
                    self.orders[index].price = price.or(stop_limit);
                    self.orders[index].stop_price = stop_price;
                    self.report(index);
                }
                self.send_result(request, live.is_some());
            }
            HostToPluginMsg::OrderCancel { request, id } => {
                self.requests.push(BrokerRequest::Cancel(Some(id.clone())));
                let live = self.live(&id);
                if let Some(index) = live {
                    self.set_status(index, OrderStatus::Cancelled);
                }
                self.send_result(request, live.is_some());
            }
            HostToPluginMsg::Flatten { request, symbol } => {
                self.requests.push(BrokerRequest::Flatten);
                self.flatten(&symbol);
                self.send_result(request, true);
            }
            HostToPluginMsg::ExecSnapshotRequest { request, symbol } => {
                let orders = self.orders.clone();
                let position = self.position(&symbol);
                self.send(&PluginToHostMsg::ExecSnapshot {
                    request,
                    symbol,
                    orders,
                    position,
                    complete: true,
                });
            }
            _ => {}
        }
    }

    fn next_ref(&self) -> String {
        (900_001 + self.orders.len()).to_string()
    }

    /// The order with this id that can still trade.
    fn live(&self, id: &str) -> Option<usize> {
        self.orders
            .iter()
            .rposition(|order| order.id.as_deref() == Some(id) && !order.status.is_final())
    }

    fn open(&mut self, mut order: OrderReport) {
        self.requests.push(BrokerRequest::Place(order.id.clone()));
        order.venue_ref = Some(self.next_ref());
        self.orders.push(order);
        if !self.stalled {
            self.answer(self.orders.len() - 1);
        }
    }

    fn answer(&mut self, index: usize) {
        let order = &mut self.orders[index];
        let rests = order.kind == OrderKind::Stop || order.role == Some(OrderRole::Target);
        match self.setup.answer {
            Answer::Reject => {
                order.text = Some("Refused by the broker.".to_string());
                self.set_status(index, OrderStatus::Rejected);
            }
            Answer::Fill if !rests => {
                let (quantity, price) = (order.quantity, order.price.unwrap_or_else(last_price));
                self.fill(index, quantity, price);
            }
            Answer::Fill | Answer::Hold => self.set_status(index, OrderStatus::Working),
        }
    }

    fn fill(&mut self, index: usize, quantity: Decimal, price: Decimal) {
        let order = &mut self.orders[index];
        let paid = order.avg_price.unwrap_or_default() * order.filled + price * quantity;
        order.filled += quantity;
        order.avg_price = Some(paid / order.filled);
        let done = order.filled >= order.quantity;
        let symbol = order.symbol.clone();
        let id = order.id.clone();
        self.set_status(
            index,
            if done {
                OrderStatus::Filled
            } else {
                OrderStatus::PartiallyFilled
            },
        );
        self.send_position(&symbol);
        if let (true, Some(id)) = (done, id) {
            self.cancel_linked(&id);
        }
    }

    fn cancel_linked(&mut self, filled: &str) {
        let others: Vec<String> = self
            .links
            .iter()
            .filter(|pair| pair.iter().any(|id| id == filled))
            .flat_map(|pair| pair.iter().filter(|id| *id != filled).cloned())
            .collect();
        for index in others
            .iter()
            .filter_map(|id| self.live(id))
            .collect::<Vec<_>>()
        {
            self.set_status(index, OrderStatus::Cancelled);
        }
    }

    fn flatten(&mut self, symbol: &str) {
        for index in 0..self.orders.len() {
            let order = &self.orders[index];
            let reached = order.own || self.setup.flatten_cancels == FlattenCancels::All;
            if order.symbol == symbol && reached && !order.status.is_final() {
                self.set_status(index, OrderStatus::Cancelled);
            }
        }
        let net = self.position(symbol).net;
        if net.is_zero() {
            return;
        }
        let side = if net > Decimal::ZERO {
            OrderSide::Sell
        } else {
            OrderSide::Buy
        };
        self.orders.push(OrderReport {
            id: None,
            own: false,
            venue_ref: Some(self.next_ref()),
            symbol: symbol.to_string(),
            side,
            kind: OrderKind::Market,
            role: Some(OrderRole::Close),
            status: OrderStatus::Working,
            quantity: net.abs(),
            filled: Decimal::ZERO,
            avg_price: None,
            price: None,
            stop_price: None,
            triggered: None,
            text: None,
        });
        self.fill(self.orders.len() - 1, net.abs(), last_price());
    }

    fn set_status(&mut self, index: usize, status: OrderStatus) {
        self.orders[index].status = status;
        self.report(index);
    }

    fn report(&mut self, index: usize) {
        self.send(&PluginToHostMsg::OrderReport(self.orders[index].clone()));
    }

    fn send_result(&mut self, request: u64, ok: bool) {
        self.send(&PluginToHostMsg::RequestResult {
            request,
            ok,
            text: (!ok).then(|| "The order is not working.".to_string()),
        });
    }

    fn position(&self, symbol: &str) -> PositionReport {
        let net = self
            .orders
            .iter()
            .filter(|order| order.symbol == symbol)
            .map(|order| match order.side {
                OrderSide::Buy => order.filled,
                OrderSide::Sell => -order.filled,
            })
            .sum();
        PositionReport {
            symbol: symbol.to_string(),
            net,
            avg_price: None,
            inferred: false,
        }
    }

    fn send_position(&mut self, symbol: &str) {
        self.send(&PluginToHostMsg::PositionReport(self.position(symbol)));
    }
}
