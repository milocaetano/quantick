//! The broker's orders and answers, with no socket and no clock.
//!
//! [`Book::take`] is one request from a plugin; what the broker says to it is read
//! with [`Book::drain`]. It reads no rule into a request and carries it out:
//! keeping the rules is the plugin's work.

use quantick_plugin_protocol::{
    AccountName, Decimal, EntryGate, HostToPluginMsg, MarginMode, OrderKind, OrderPlace,
    OrderReport, OrderRole, OrderSide, OrderStatus, PluginDataMode, PluginToHostMsg,
    PositionReport, ProtectPlace, TradeMode,
};

use crate::driver::Market;
use crate::scenarios::{AccountChange, BrokerRequest, Hold};

/// An order rests until [`Book::fill`]; the closing order of a flatten fills at once
/// unless [`Hold::Closes`] is on.
#[derive(Debug, Default)]
pub struct Book {
    blocked: bool,
    /// What of the account changed since the start.
    changed: Vec<AccountChange>,
    holds: Vec<Hold>,
    orders: Vec<OrderReport>,
    /// Pairs of ids of which the fill of one cancels the other.
    links: Vec<[String; 2]>,
    /// Cancels received under [`Hold::Cancels`].
    cancels: Vec<(u64, String)>,
    /// The positions shown under [`Hold::Position`].
    frozen: Vec<PositionReport>,
    requests: Vec<BrokerRequest>,
    out: Vec<PluginToHostMsg>,
}

impl Book {
    /// What the broker said since the last call, oldest first.
    pub fn drain(&mut self) -> Vec<PluginToHostMsg> {
        std::mem::take(&mut self.out)
    }

    #[must_use]
    pub fn market() -> Market {
        Market {
            symbol: "WINZ26".to_string(),
            other: "WDOF27".to_string(),
            last: last_price(),
            tick: Decimal::from(5),
        }
    }

    /// Say the price step of `symbol`, as a broker's quote does.
    pub fn say_tick(&mut self, symbol: &str, tick: Decimal) {
        self.out.push(PluginToHostMsg::QuoteReference {
            symbol: symbol.to_owned(),
            timestamp_ms: 0,
            prev_close: None,
            open: None,
            high: None,
            low: None,
            last: None,
            tick_size: Some(tick),
            data_mode: PluginDataMode::default(),
            day_open: None,
            valid_from_ms: None,
            valid_until_ms: None,
        });
    }

    #[must_use]
    pub fn orders(&self) -> &[OrderReport] {
        &self.orders
    }

    #[must_use]
    pub fn requests(&self) -> &[BrokerRequest] {
        &self.requests
    }

    /// Go on with another account, on which there is nothing yet. Each part of its
    /// name has two values, so a second change of one goes back.
    pub fn change_account(&mut self, what: AccountChange) {
        if self.changed.contains(&what) {
            self.changed.retain(|changed| *changed != what);
        } else {
            self.changed.push(what);
        }
        self.orders.clear();
        self.links.clear();
        self.cancels.clear();
        self.frozen.clear();
        self.say_account();
    }

    /// Say what a new connection gets: the account, every order but the ones not
    /// answered yet, and `exec_status` last.
    pub fn greet(&mut self) {
        self.out.clear();
        self.say_account();
        let answered = |order: &&OrderReport| order.status != OrderStatus::Queued;
        let known = self.orders.iter().filter(answered).cloned();
        self.out.extend(known.map(PluginToHostMsg::OrderReport));
        self.say_entry_gate();
    }

    fn say_account(&mut self) {
        let changed = |what| self.changed.contains(&what);
        let (login, server, trade_mode) = (
            100_200 + u64::from(changed(AccountChange::Login)),
            if changed(AccountChange::Server) {
                "other-server"
            } else {
                "example-server"
            },
            if changed(AccountChange::TradeMode) {
                TradeMode::Contest
            } else {
                TradeMode::Demo
            },
        );
        self.out.push(PluginToHostMsg::ExecAccount {
            login,
            server: server.to_string(),
            company: "Example Broker".to_string(),
            trade_mode,
            margin_mode: MarginMode::Netting,
            balance: Some(Decimal::from(10_000)),
            currency: "BRL".to_string(),
        });
    }

    fn say_entry_gate(&mut self) {
        let entries = if self.blocked {
            EntryGate::Blocked
        } else {
            EntryGate::Allowed
        };
        let sentence = "Order entry is not available.";
        self.out.push(PluginToHostMsg::ExecStatus {
            entries,
            sentence: self.blocked.then(|| sentence.to_string()),
        });
    }

    pub fn block_entries(&mut self) {
        self.blocked = true;
        self.say_entry_gate();
    }

    /// Turn a [`Hold`] on or off; off does what waited, but a resting close stays.
    pub fn hold(&mut self, what: Hold, held: bool) {
        self.holds.retain(|hold| *hold != what);
        if held {
            if what == Hold::Position {
                self.frozen = self.positions();
            }
            self.holds.push(what);
            return;
        }
        match what {
            Hold::Orders => {
                for index in 0..self.orders.len() {
                    if self.orders[index].status == OrderStatus::Queued {
                        self.answer(index);
                    }
                }
            }
            Hold::Cancels => {
                for (request, id) in std::mem::take(&mut self.cancels) {
                    self.cancel(request, &id);
                }
            }
            Hold::Position | Hold::NoPosition => {
                let now = self.positions();
                self.out
                    .extend(now.into_iter().map(PluginToHostMsg::PositionReport));
            }
            Hold::CancelsAfterFirst | Hold::Closes => {}
        }
    }

    pub fn take(&mut self, message: HostToPluginMsg) {
        match message {
            HostToPluginMsg::ExecWatch { symbol } => self.say_position(&symbol),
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
                ..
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
            HostToPluginMsg::OrderCancel { request, id, .. } => {
                let named = self.live(&id).map(|index| self.orders[index].id.clone());
                let named = named.unwrap_or_else(|| Some(id.clone()));
                self.requests.push(BrokerRequest::Cancel(named));
                if self.holds.contains(&Hold::Cancels) {
                    self.cancels.push((request, id));
                } else {
                    self.cancel(request, &id);
                    if self.holds.contains(&Hold::CancelsAfterFirst) {
                        self.hold(Hold::CancelsAfterFirst, false);
                        self.hold(Hold::Cancels, true);
                    }
                }
            }
            HostToPluginMsg::ExecSnapshotRequest { request, symbol } => {
                self.out.push(PluginToHostMsg::ExecSnapshot {
                    request,
                    orders: self.orders.clone(),
                    position: self.shown(&symbol),
                    symbol,
                    complete: true,
                });
            }
            _ => {}
        }
    }

    fn cancel(&mut self, request: u64, id: &str) {
        let live = self.live(id);
        if let Some(index) = live {
            self.set_status(index, OrderStatus::Cancelled);
        }
        self.send_result(request, live.is_some());
    }

    fn next_ref(&self) -> String {
        (900_001 + self.orders.len()).to_string()
    }

    /// The order with this id, or this `venue_ref`, that can still trade.
    fn live(&self, id: &str) -> Option<usize> {
        self.orders.iter().rposition(|order| {
            let named = order.id.as_deref() == Some(id) || order.venue_ref.as_deref() == Some(id);
            named && !order.status.is_final()
        })
    }

    fn open(&mut self, mut order: OrderReport) {
        self.requests.push(BrokerRequest::Place(order.id.clone()));
        order.venue_ref = Some(self.next_ref());
        self.orders.push(order);
        if !self.holds.contains(&Hold::Orders) {
            self.answer(self.orders.len() - 1);
        }
    }

    /// Rest an order the core did not send, far from the market.
    pub fn place_foreign(&mut self) {
        let market = Self::market();
        let mut order = queued(&OrderPlace {
            account: AccountName {
                login: 0,
                server: String::new(),
                trade_mode: TradeMode::Unknown,
            },
            id: String::new(),
            symbol: market.symbol,
            side: OrderSide::Buy,
            kind: OrderKind::Limit,
            role: OrderRole::Entry,
            quantity: Decimal::ONE,
            price: Some(market.last - market.tick * Decimal::from(50)),
            stop_price: None,
            stop_limit: None,
        });
        order.id = None;
        order.own = false;
        order.role = None;
        order.venue_ref = Some(self.next_ref());
        self.orders.push(order);
        self.set_status(self.orders.len() - 1, OrderStatus::Working);
    }

    fn answer(&mut self, index: usize) {
        let order = &self.orders[index];
        let flattens = order.kind == OrderKind::Market && order.role == Some(OrderRole::Close);
        if flattens && !self.holds.contains(&Hold::Closes) {
            let quantity = order.quantity;
            self.fill_at(index, quantity, last_price());
        } else {
            self.set_status(index, OrderStatus::Working);
        }
    }

    /// Trade `quantity` of the live order `id`.
    pub fn fill(&mut self, id: &str, quantity: Decimal, price: Decimal) {
        if let Some(index) = self.live(id) {
            self.fill_at(index, quantity, price);
        }
    }

    fn fill_at(&mut self, index: usize, quantity: Decimal, price: Decimal) {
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
        let left = self.orders[index].quantity - self.orders[index].filled;
        self.say_position(&symbol);
        let Some(id) = id else { return };
        for other in self.linked(&id) {
            if done {
                self.set_status(other, OrderStatus::Cancelled);
            } else {
                self.orders[other].quantity = left;
                self.report(other);
            }
        }
    }

    /// The price of the stop `id` traded: what it becomes rests until [`Book::fill`].
    pub fn trigger(&mut self, id: &str) {
        if let Some(index) = self.live(id) {
            self.orders[index].triggered = Some(true);
            self.report(index);
        }
    }

    /// The live orders linked to `filled`.
    fn linked(&self, filled: &str) -> Vec<usize> {
        let others: Vec<String> = self
            .links
            .iter()
            .filter(|pair| pair.iter().any(|id| id == filled))
            .flat_map(|pair| pair.iter().filter(|id| *id != filled).cloned())
            .collect();
        others.iter().filter_map(|id| self.live(id)).collect()
    }

    fn set_status(&mut self, index: usize, status: OrderStatus) {
        self.orders[index].status = status;
        self.report(index);
    }

    fn report(&mut self, index: usize) {
        self.out
            .push(PluginToHostMsg::OrderReport(self.orders[index].clone()));
    }

    fn send_result(&mut self, request: u64, ok: bool) {
        self.out.push(PluginToHostMsg::RequestResult {
            request,
            ok,
            reason: None,
            text: (!ok).then(|| "The order is not working.".to_string()),
        });
    }

    fn positions(&self) -> Vec<PositionReport> {
        let market = Self::market();
        let net = |symbol: &String| {
            let fills = self.orders.iter().filter(|order| order.symbol == *symbol);
            fills.map(signed_fill).sum()
        };
        [market.symbol, market.other]
            .into_iter()
            .map(|symbol| PositionReport {
                net: Some(net(&symbol)),
                symbol,
                avg_price: None,
                inferred: false,
            })
            .collect()
    }

    /// The position the broker shows, which lags under [`Hold::Position`]
    /// and has no `net` under [`Hold::NoPosition`].
    fn shown(&self, symbol: &str) -> PositionReport {
        if self.holds.contains(&Hold::NoPosition) {
            return PositionReport {
                symbol: symbol.to_string(),
                net: None,
                avg_price: None,
                inferred: true,
            };
        }
        let positions = if self.holds.contains(&Hold::Position) {
            self.frozen.clone()
        } else {
            self.positions()
        };
        let flat = PositionReport {
            symbol: symbol.to_string(),
            net: Some(Decimal::ZERO),
            avg_price: None,
            inferred: false,
        };
        let mut positions = positions.into_iter();
        positions.find(|p| p.symbol == symbol).unwrap_or(flat)
    }

    fn say_position(&mut self, symbol: &str) {
        let shown = self.shown(symbol);
        self.out.push(PluginToHostMsg::PositionReport(shown));
    }
}

fn last_price() -> Decimal {
    Decimal::from(168_000)
}

/// What an order added to the position, negative for a sale.
#[must_use]
pub fn signed_fill(order: &OrderReport) -> Decimal {
    match order.side {
        OrderSide::Buy => order.filled,
        OrderSide::Sell => -order.filled,
    }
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
        reason: None,
        text: None,
    }
}

/// The reports of a protective set nobody has answered yet, the stop first.
#[must_use]
pub fn queued_set(set: &ProtectPlace) -> Vec<OrderReport> {
    let order = |id: &String, kind, role, price, stop_price, stop_limit| {
        let mut report = queued(&OrderPlace {
            account: set.account.clone(),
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
