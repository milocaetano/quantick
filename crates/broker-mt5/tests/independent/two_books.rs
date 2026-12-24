//! A terminal with two assets behind one fake bridge, each with its own
//! position, orders and deals. The bridge follows one at a time, as the real
//! one does: told to watch another, it starts that one's deals from the first.
#![allow(
    dead_code,
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use std::collections::BTreeMap;

use quantick_broker_mt5::fake::FakeBridgeHandle;
use rust_decimal::Decimal;
use serde_json::{Value, json};

pub const MAGIC: u64 = 7_710_001;

#[derive(Debug, Clone)]
struct Order {
    ticket: u64,
    left: i64,
    kind: String,
    close: bool,
}

/// One asset at the broker.
#[derive(Debug, Default)]
pub struct Book {
    pub net: i64,
    pub price: i64,
    average: Decimal,
    /// The points of every close, in contracts times points.
    pub realised: Decimal,
    position: u64,
    orders: Vec<Order>,
    deals: Vec<Value>,
}

pub struct TwoBooks {
    pub bridge: FakeBridgeHandle,
    pub books: BTreeMap<String, Book>,
    pub now: i64,
    pub log: Vec<String>,
    /// The next closes are refused.
    pub refuse_closes: u32,
    /// The next entries never go out, and their answer does not say so.
    pub unclear_entries: u32,
    /// The bridge reads nothing and says nothing, and its link is up.
    pub deaf: bool,
    watching: Option<String>,
    deals_sent: usize,
    ended: Vec<(u64, &'static str)>,
    cache: BTreeMap<String, Value>,
    tickets: u64,
    processes: u32,
}

impl TwoBooks {
    /// `(symbol, net, price)` of each asset.
    pub fn new(bridge: FakeBridgeHandle, assets: &[(&str, i64, i64)]) -> Self {
        let books = (assets.iter().zip(70..))
            .map(|((symbol, net, price), position)| {
                let book = Book {
                    net: *net,
                    price: *price,
                    average: Decimal::from(*price),
                    position,
                    ..Book::default()
                };
                ((*symbol).to_owned(), book)
            })
            .collect();
        Self {
            bridge,
            books,
            now: 0,
            log: Vec::new(),
            refuse_closes: 0,
            unclear_entries: 0,
            deaf: false,
            watching: None,
            deals_sent: 0,
            ended: Vec::new(),
            cache: BTreeMap::new(),
            tickets: 900,
            processes: 1,
        }
    }

    pub fn at(&mut self, symbol: &str) -> &mut Book {
        self.books.get_mut(symbol).unwrap()
    }

    pub fn watching(&self) -> &str {
        self.watching.as_deref().unwrap_or("")
    }

    pub fn resting(&self, symbol: &str) -> usize {
        self.books[symbol].orders.len()
    }

    pub fn did(&self) -> String {
        self.log.join(", ")
    }

    fn ticket(&mut self) -> u64 {
        self.tickets += 1;
        self.tickets
    }

    /// Answer everything sent.
    pub fn accept(&mut self) {
        if self.deaf {
            return;
        }
        for request in self.bridge.take_sent() {
            let id = request["id"].as_str().unwrap().to_owned();
            let mut line = if let Some(known) = self.cache.get(&id) {
                known.clone()
            } else if request["replay_only"] == true {
                json!({"retcode": null, "unknown": true, "error": "never received: not executed"})
            } else {
                self.execute(&request)
            };
            line["type"] = json!("reply");
            line["id"] = json!(id.clone());
            self.cache.insert(id, line.clone());
            self.bridge.push(&line);
        }
    }

    fn done(ticket: u64) -> Value {
        json!({
            "retcode": 10009, "comment": "done", "order": ticket, "deal": 0,
            "volume": "0", "price": "0", "cached": false,
        })
    }

    fn refused(&mut self, what: String) -> Value {
        self.log.push(format!("{what} refused"));
        json!({"retcode": 10006, "comment": "Request rejected", "order": 0})
    }

    fn execute(&mut self, request: &Value) -> Value {
        let kind = request["type"].as_str().unwrap();
        match kind {
            "watch" => {
                let symbol = request["symbol"].as_str().map(str::to_owned);
                if symbol != self.watching {
                    self.ended.clear();
                    self.deals_sent = 0;
                    self.watching = symbol;
                }
                return json!({"retcode": null});
            }
            "submit" | "close" | "cancel" => {}
            _ => return json!({"retcode": null}),
        }
        if (request["expires_ms"].as_i64()).is_some_and(|at| self.now >= at) {
            self.log.push(format!("{kind} expired"));
            return json!({"retcode": null, "error": "expired: not executed"});
        }
        if kind == "cancel" {
            let ticket = request["order"].as_u64().unwrap();
            let found = (self.books.iter_mut()).find_map(|(symbol, book)| {
                let at = book
                    .orders
                    .iter()
                    .position(|order| order.ticket == ticket)?;
                book.orders.remove(at);
                Some(symbol.clone())
            });
            let Some(symbol) = found else {
                return self.refused(format!("cancel {ticket}"));
            };
            self.log.push(format!("{symbol} cancel"));
            self.end(&symbol, ticket, "canceled");
            return Self::done(ticket);
        }
        let volume: i64 = request["volume"].as_str().unwrap().parse().unwrap();
        let (symbol, signed) = if kind == "close" {
            let position = request["position"].as_u64().unwrap();
            let open = (self.books.iter()).find(|(_, b)| b.position == position && b.net != 0);
            let Some((symbol, book)) = open else {
                self.log.push("close of nothing".to_owned());
                return json!({"retcode": null, "error": "position is not open: nothing to close"});
            };
            let signed = -book.net.signum() * volume.min(book.net.abs());
            (symbol.clone(), signed)
        } else {
            let side = if request["side"] == "buy" { 1 } else { -1 };
            (
                request["symbol"].as_str().unwrap().to_owned(),
                side * volume,
            )
        };
        if kind == "close" && self.refuse_closes > 0 {
            self.refuse_closes -= 1;
            return self.refused(format!("{symbol} close {signed}"));
        }
        if kind == "submit" && self.unclear_entries > 0 {
            self.unclear_entries -= 1;
            self.log.push(format!("{symbol} unclear {signed}"));
            return json!({"retcode": 10012, "comment": "Request timed out", "order": 0});
        }
        self.log.push(format!("{symbol} {kind} {signed}"));
        let ticket = self.ticket();
        self.at(&symbol).orders.push(Order {
            ticket,
            left: signed,
            kind: request["kind"].as_str().unwrap_or("market").to_owned(),
            close: kind == "close",
        });
        Self::done(ticket)
    }

    /// The bridge follows only the orders of the asset it watches.
    fn end(&mut self, symbol: &str, ticket: u64, how: &'static str) {
        if self.watching.as_deref() == Some(symbol) {
            self.ended.push((ticket, how));
        }
    }

    // --- the exchange -------------------------------------------------------

    /// Fill up to `most` of the oldest order that does not rest.
    pub fn fill(&mut self, symbol: &str, most: i64) {
        let orders = &self.books[symbol].orders;
        if let Some(at) = orders.iter().position(|order| order.kind != "limit") {
            self.fill_at(symbol, at, most);
        }
    }

    pub fn fill_all(&mut self) {
        let symbols: Vec<String> = self.books.keys().cloned().collect();
        for symbol in symbols {
            while self.books[&symbol].orders.iter().any(|o| o.kind != "limit") {
                self.fill(&symbol, i64::MAX);
            }
        }
    }

    fn fill_at(&mut self, symbol: &str, at: usize, most: i64) {
        let order = self.books[symbol].orders[at].clone();
        let part = order.left.signum() * order.left.abs().min(most);
        self.deal(symbol, order.ticket, part, "expert");
        let book = self.at(symbol);
        book.orders[at].left -= part;
        if book.orders[at].left == 0 {
            book.orders.remove(at);
            self.end(symbol, order.ticket, "filled");
        }
    }

    /// The exchange drops what is left of the oldest order.
    pub fn drop_oldest(&mut self, symbol: &str) {
        if !self.books[symbol].orders.is_empty() {
            let order = self.at(symbol).orders.remove(0);
            self.log.push(format!("{symbol} dropped {}", order.left));
            self.end(symbol, order.ticket, "canceled");
        }
    }

    /// The protective stop takes up to `most` off.
    pub fn stop(&mut self, symbol: &str, most: i64) {
        let net = self.books[symbol].net;
        if net != 0 {
            let ticket = self.ticket();
            self.deal(symbol, ticket, -net.signum() * net.abs().min(most), "sl");
        }
    }

    fn deal(&mut self, symbol: &str, order: u64, signed: i64, reason: &str) {
        let deal = self.ticket();
        let (side, magic) = (if signed > 0 { "buy" } else { "sell" }, MAGIC);
        let book = self.books.get_mut(symbol).unwrap();
        let (before, price) = (book.net, Decimal::from(book.price));
        book.net += signed;
        let adds = before == 0 || before.signum() == signed.signum();
        let turned = !adds && book.net != 0 && book.net.signum() != before.signum();
        if adds {
            let held = Decimal::from(before.abs());
            let size = Decimal::from(signed.abs());
            book.average = (book.average * held + price * size) / (held + size);
        } else {
            let closed = Decimal::from(before.signum() * before.abs().min(signed.abs()));
            book.realised += (price - book.average) * closed;
        }
        if before == 0 || turned {
            book.average = price;
            book.position = order;
        }
        let entry = match (adds, turned) {
            (true, _) => "in",
            (_, true) => "inout",
            _ => "out",
        };
        book.deals.push(json!({
            "ticket": deal, "order": order, "position_id": book.position,
            "side": side, "entry": entry, "reason": reason,
            "volume": signed.abs().to_string(), "price": book.price.to_string(),
            "magic": magic, "time_msc": 0,
        }));
        self.log.push(format!(
            "[{symbol} {reason} {before} to {} at {price}]",
            book.net
        ));
    }

    // --- the bridge's state ---------------------------------------------------

    pub fn state(&mut self) {
        let Some(symbol) = self.watching.clone().filter(|_| !self.deaf) else {
            return;
        };
        let account = json!({
            "login": 1_234_567, "server": "Broker-1", "company": "Broker Ltd",
            "trade_mode": "real", "margin_mode": "exchange",
            "balance": "100000.00", "currency": "BRL",
        });
        let elsewhere: Vec<Value> = (self.books.iter())
            .filter(|(other, book)| **other != symbol && (book.net != 0 || !book.orders.is_empty()))
            .map(|(other, book)| {
                json!({
                    "symbol": other, "net_volume": book.net.to_string(),
                    "positions": i32::from(book.net != 0), "orders": book.orders.len(),
                })
            })
            .collect();
        let (mut positions, mut orders, mut deals) = (Vec::new(), Vec::new(), Vec::new());
        if let Some(book) = self.books.get(&symbol) {
            if book.net != 0 {
                positions.push(json!({
                    "ticket": book.position, "side": if book.net > 0 { "buy" } else { "sell" },
                    "volume": book.net.abs().to_string(),
                    "price_open": book.average.to_string(),
                    "sl": null, "tp": null, "magic": MAGIC, "time_msc": 0,
                }));
            }
            orders.extend(book.orders.iter().map(|order| {
                json!({
                    "ticket": order.ticket,
                    "side": if order.left > 0 { "buy" } else { "sell" },
                    "kind": order.kind.as_str(), "volume": order.left.abs().to_string(),
                    "price": book.price.to_string(), "sl": null, "tp": null,
                    "magic": MAGIC, "time_setup_msc": 0,
                })
            }));
            deals.extend(book.deals[self.deals_sent..].iter().cloned());
            self.deals_sent = book.deals.len();
        }
        let ended: Vec<Value> = (std::mem::take(&mut self.ended).iter())
            .map(|(ticket, how)| json!({"ticket": ticket, "state": how}))
            .collect();
        self.bridge.push(&json!({
            "type": "state", "symbol": symbol, "halted": false, "account": account,
            "positions": positions, "orders": orders, "deals": deals,
            "closed_orders": ended, "own_elsewhere": elsewhere,
        }));
    }

    /// A new connection of the app, to a new bridge.
    pub fn replace_bridge(&mut self, bridge: FakeBridgeHandle) {
        self.bridge = bridge;
        self.reconnect(false);
    }

    /// The bridge's session breaks and comes back.
    pub fn reconnect(&mut self, same_process: bool) {
        let _never_read = self.bridge.take_sent();
        self.watching = None;
        self.deals_sent = 0;
        self.ended.clear();
        if !same_process {
            self.cache.clear();
            self.processes += 1;
        }
        self.bridge.connect(&format!("bridge-{}", self.processes));
    }
}
