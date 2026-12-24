//! One scenario per rule of the execution section of `docs/plugins/PROTOCOL.md`.
//!
//! A scenario judges the plugin by what reached the broker, read through
//! [`Broker`], and by what the plugin told the core. It passes only after it saw
//! everything the rule asks for; a deadline that passes is a [`Failure`].

use std::collections::BTreeSet;
use std::thread;
use std::time::{Duration, Instant};

use quantick_plugin_protocol::{
    Decimal, EntryGate, FLATTEN_ID_PREFIX, FlattenCancels, HostToPluginMsg, OrderKind, OrderPlace,
    OrderReport, OrderRole, OrderSide, OrderStatus, PluginToHostMsg, PositionReport, ProtectPlace,
    StopStyle,
};

use crate::fake_core::{Failure, FakeCore, Goodbye};

/// The pause before an incomplete snapshot is asked for again.
const RETRY: Duration = Duration::from_millis(50);
/// What a busy machine may add to a limit of the protocol.
const GRACE: Duration = Duration::from_secs(2);
/// How often a scenario that stalled itself is tried.
const ATTEMPTS: usize = 3;

/// The caller's fake broker, behind the plugin under test. A hook acts at once
/// and panics when it cannot.
pub trait Broker {
    /// The symbols the scenarios trade.
    fn market(&self) -> Market;
    /// Every request that asked the broker to change something, oldest first.
    /// A plugin whose venue has no flatten shows its cancels and closing order.
    fn requests_received(&mut self) -> Vec<BrokerRequest>;
    /// Trade `quantity` of the order the core calls `id`.
    fn fill(&mut self, id: &str, quantity: Decimal, price: Decimal);
    /// Turn a [`Hold`] on or off; off does what waited, but a resting close stays.
    fn hold(&mut self, what: Hold, held: bool);
    /// Bring about whatever makes this plugin report `entries: "blocked"`.
    fn block_entries(&mut self);
    /// Rest an order the core did not send, far from the market.
    fn place_foreign(&mut self);
    /// Cut the plugin's link and keep it down, or let it connect again.
    fn link(&mut self, up: bool);
}

/// What a broker can be told to hold back. Everything else goes on as usual.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Hold {
    /// New orders are received and not answered, nor shown to a plugin that
    /// connects again.
    Orders,
    /// Cancels are received and not answered.
    Cancels,
    /// A closing order of a flatten received now rests until [`Broker::fill`].
    Closes,
    /// The position keeps the value it had, while fills are reported.
    Position,
}

/// Two tradable symbols and prices near their market. An order a few ticks away
/// from `last` must rest until [`Broker::fill`].
#[derive(Debug, Clone)]
pub struct Market {
    pub symbol: String,
    pub other: String,
    pub last: Decimal,
    pub tick: Decimal,
}

/// A request the broker received, naming the order's id, that of a flatten's
/// closing order included; `None` is an order the plugin did not send.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BrokerRequest {
    Place(Option<String>),
    Amend(Option<String>),
    Cancel(Option<String>),
    /// The venue's own flatten, when it has one.
    Flatten,
}

/// A rule and the function that checks it.
#[derive(Debug, Clone, Copy)]
pub struct Scenario {
    pub name: &'static str,
    /// What the plugin must do.
    pub rule: &'static str,
    /// Whether a correct core can produce this sequence. The others repeat an id
    /// or a request, or send what a core must hold back.
    pub core: bool,
    /// Runs on a plugin just launched and a broker with an empty book.
    pub run: fn(&mut FakeCore, &mut dyn Broker) -> Result<(), Failure>,
}

macro_rules! scenarios {
    ($($name:ident $core:literal $rule:literal,)*) => {
        /// Every scenario.
        pub const ALL: &[Scenario] = &[$(Scenario {
            name: stringify!($name),
            rule: $rule,
            core: $core,
            run: $name,
        }),*];
    };
}

scenarios! {
    repeated_order_is_sent_once false "rule 1: an id reaches the broker at most once",
    unanswered_order_is_never_rejected false "rule 1: a repeat is not rejected while the first send may be live",
    repeated_set_is_a_repeat_as_a_whole false "rule 1: a protective set that repeats either id sends nothing, and says what became of the new id",
    second_set_waits_for_a_live_one false "rules 8 and 9: a new set is refused while an earlier one is live, not while it is unknown",
    cancel_passes_waiting_entries true "rules 3 and 10: a cancel is never queued behind an entry, and drops a queued one",
    flatten_passes_waiting_entries true "rules 3 and 11: a flatten is never queued behind an entry, and drops queued ones",
    closes_are_never_queued false "rule 10: a close and a flatten are sent at once or refused, and never sent later",
    blocked_entries_keep_exits false "rules 1, 4 and 8: blocked entries still cancel, amend, protect, close and flatten",
    end_of_file_sends_nothing true "rule 5: at end of file, send nothing more and exit",
    shutdown_sends_nothing true "rule 5: at shutdown, send nothing more and exit",
    restart_keeps_ids false "rules 1 and 2: a restarted plugin still knows the core's orders",
    snapshot_lists_final_orders false "a snapshot lists the final orders of the session, refused ones included",
    foreign_order_is_left_alone true "rules 6 and 12: a foreign order is own: false; a flatten cancels it when declared, or names it",
    flatten_runs_once_per_request false "rule 11: each new request is carried out, and a repeated one only answered again",
    flatten_is_per_symbol true "rule 11: a flatten of one symbol does not touch that of another",
    flatten_closes_what_is_open_after_its_cancels true "rule 11: a flatten waits for its cancels and counts the fills seen by then",
    flatten_waits_two_seconds_for_its_cancels true "rule 11: a flatten closes 2 s after the first one it replaced, and the replaced one closes nothing",
    flatten_cancels_a_resting_close true "rules 6 and 11: a later flatten cancels the closing order of an earlier one",
    flatten_order_keeps_its_id true "rules 2 and 12: the closing order is own: false, role close, flatten-<request>, after a restart too",
    unanswered_close_is_unknown true "rule 12: an unanswered closing order is reported unknown, and the flatten answered, within 6 s",
    lagging_position_is_said true "a position includes every fill reported, or is inferred; flat by inference is not sent: true",
    amend_keeps_omitted_prices false "an amend changes the prices it carries, and carries at least one",
    linked_exits_match_the_declaration false "a pair is linked, or refused without linked_exits",
    lost_link_is_said false "rule 7: without a link, unknown is said and nothing is guessed",
    refused_line_is_answered false "a line that cannot be read is answered when it names an id or a request, and the session goes on",
}

type Outcome = Result<(), Failure>;

fn ensure(kept: bool, broken: impl Into<String>) -> Outcome {
    if kept {
        return Ok(());
    }
    Err(Failure::Broken(broken.into()))
}

/// A session watching the broker's symbol, and the moves scenarios share.
struct Stage<'a> {
    core: &'a mut FakeCore,
    broker: &'a mut dyn Broker,
    market: Market,
}

impl<'a> Stage<'a> {
    const SIZE: Decimal = Decimal::TWO;

    fn open(core: &'a mut FakeCore, broker: &'a mut dyn Broker) -> Result<Self, Failure> {
        let market = broker.market();
        let mut stage = Self {
            core,
            broker,
            market,
        };
        stage.watch()?;
        Ok(stage)
    }

    /// What the core does first in every session.
    fn watch(&mut self) -> Outcome {
        self.link(true)?;
        let symbol = self.market.symbol.clone();
        self.core.send(&HostToPluginMsg::ExecWatch { symbol })
    }

    fn link(&mut self, up: bool) -> Outcome {
        self.core
            .wait_for(&format!("exec_link up: {up}"), |message| match message {
                PluginToHostMsg::ExecLink { up: now, .. } if *now == up => Some(()),
                _ => None,
            })
    }

    fn price(&self, ticks: i64) -> Decimal {
        self.market.last + self.market.tick * Decimal::from(ticks)
    }

    fn limit(&self, id: &str, role: OrderRole, side: OrderSide, ticks: i64) -> HostToPluginMsg {
        HostToPluginMsg::OrderPlace(OrderPlace {
            id: id.to_string(),
            symbol: self.market.symbol.clone(),
            side,
            kind: OrderKind::Limit,
            role,
            quantity: Self::SIZE,
            price: Some(self.price(ticks)),
            stop_price: None,
            stop_limit: None,
        })
    }

    fn entry(&self, id: &str) -> HostToPluginMsg {
        self.limit(id, OrderRole::Entry, OrderSide::Buy, -10)
    }

    /// The set protecting a long position, and its ids: a stop, and a target when
    /// `pair`.
    fn set(&self, name: &str, pair: bool) -> (HostToPluginMsg, Vec<String>) {
        let stop_id = format!("{name}-stop");
        let target_id = format!("{name}-target");
        let limited = self.core.execution().stops == StopStyle::Limit;
        let set = ProtectPlace {
            stop_id: Some(stop_id.clone()),
            target_id: pair.then(|| target_id.clone()),
            symbol: self.market.symbol.clone(),
            side: OrderSide::Sell,
            quantity: Self::SIZE,
            stop_price: Some(self.price(-40)),
            stop_limit: limited.then(|| self.price(-50)),
            target_price: pair.then(|| self.price(40)),
        };
        let ids = std::iter::once(stop_id)
            .chain(pair.then_some(target_id))
            .collect();
        (HostToPluginMsg::ProtectPlace(set), ids)
    }

    /// The set `name` again, with a new id for its stop or its target.
    fn partly_repeated(&self, name: &str, new_id: &str) -> HostToPluginMsg {
        let (mut message, _) = self.set(name, true);
        if let HostToPluginMsg::ProtectPlace(set) = &mut message {
            let replaced = if new_id == "new-stop" {
                &mut set.stop_id
            } else {
                &mut set.target_id
            };
            *replaced = Some(new_id.to_string());
        }
        message
    }

    /// Whether this plugin takes a stop and a target in one set.
    fn pairs(&self) -> bool {
        self.core.execution().linked_exits
    }

    fn place_entry(&mut self, id: &str) -> Outcome {
        self.core.send(&self.entry(id))?;
        self.core.order(id, OrderStatus::Working).map(drop)
    }

    fn protect(&mut self, name: &str) -> Result<Vec<String>, Failure> {
        let (set, ids) = self.set(name, self.pairs());
        self.core.send(&set)?;
        for id in &ids {
            self.core.order(id, OrderStatus::Working)?;
        }
        Ok(ids)
    }

    /// Enter and fill, for a long position of [`Self::SIZE`].
    fn open_position(&mut self, id: &str) -> Outcome {
        self.place_entry(id)?;
        self.broker.fill(id, Self::SIZE, self.price(-10));
        self.core.order(id, OrderStatus::Filled)?;
        self.net(Self::SIZE)
    }

    /// Wait until the newest position is `net`.
    fn net(&mut self, net: Decimal) -> Outcome {
        self.core.position(&self.market.symbol, net)
    }

    /// The first report on `id` since the last send.
    fn answer(&mut self, id: &str) -> Result<OrderReport, Failure> {
        self.core.wait_for(
            &format!("a new report on '{id}'"),
            |message| match message {
                PluginToHostMsg::OrderReport(report) if report.id.as_deref() == Some(id) => {
                    Some(report.clone())
                }
                _ => None,
            },
        )
    }

    /// The answer to a repeated id must be one of the states it may be in.
    fn repeated(&mut self, id: &str, allowed: &[OrderStatus]) -> Outcome {
        let status = self.answer(id)?.status;
        ensure(
            allowed.contains(&status),
            format!("the repeat of '{id}' was reported {status:?}, not {allowed:?}"),
        )
    }

    fn refused(&mut self, id: &str) -> Outcome {
        let report = self.answer(id)?;
        ensure(
            report.status == OrderStatus::Rejected && report.text.is_some(),
            format!(
                "'{id}' must be rejected with a text, and is {:?}",
                report.status
            ),
        )
    }

    /// An order cancelled before anything of it traded.
    fn dropped(&mut self, id: &str) -> Outcome {
        let report = self.core.order(id, OrderStatus::Cancelled)?;
        ensure(
            report.filled.is_zero(),
            format!("'{id}' was dropped with {} filled", report.filled),
        )
    }

    fn result(&mut self, request: u64, expected: bool) -> Outcome {
        let ok =
            self.core.wait_for(
                &format!("the result of request {request}"),
                |message| match message {
                    PluginToHostMsg::RequestResult {
                        request: answered,
                        ok,
                        ..
                    } if *answered == request => Some(*ok),
                    _ => None,
                },
            )?;
        ensure(
            ok == expected,
            format!("request {request} was answered ok: {ok}"),
        )
    }

    fn cancel(&mut self, id: &str) -> Result<u64, Failure> {
        let request = self.core.request();
        let id = id.to_string();
        self.core
            .send(&HostToPluginMsg::OrderCancel { request, id })?;
        Ok(request)
    }

    fn flatten(&mut self) -> Result<u64, Failure> {
        let request = self.core.request();
        self.send_flatten(request)?;
        Ok(request)
    }

    fn send_flatten(&mut self, request: u64) -> Outcome {
        let symbol = self.market.symbol.clone();
        self.core
            .send(&HostToPluginMsg::Flatten { request, symbol })
    }

    /// The answer to a flatten, in time, and the orders it says are left.
    fn flattened(&mut self, request: u64, expected: bool) -> Result<Vec<OrderReport>, Failure> {
        let (sent, orders) = self.flatten_result(request)?;
        ensure(
            sent == expected,
            format!("flatten {request} was answered sent: {sent}"),
        )?;
        Ok(orders)
    }

    fn flatten_result(&mut self, request: u64) -> Result<(bool, Vec<OrderReport>), Failure> {
        let deadline = Instant::now() + self.core.limits().flatten + GRACE;
        let deadline = deadline.min(self.core.deadline());
        self.core
            .wait_any(deadline, "a flatten_result", |message| match message {
                PluginToHostMsg::FlattenResult {
                    request: answered,
                    sent,
                    orders,
                    ..
                } if *answered == request => Some((*sent, orders.clone())),
                _ => None,
            })
    }

    /// Flatten, and see it answered and the position flat.
    fn flatten_all(&mut self) -> Result<Vec<OrderReport>, Failure> {
        let request = self.flatten()?;
        let orders = self.flattened(request, true)?;
        self.net(Decimal::ZERO)?;
        Ok(orders)
    }

    /// Wait until the broker received `count` flattens, and never see more. The
    /// closing orders of one request are one flatten.
    fn closes(&mut self, count: usize) -> Outcome {
        let broker = &mut *self.broker;
        let mut seen = 0;
        self.core
            .wait_until("the broker to receive a flatten", || {
                let received = broker.requests_received();
                let orders: BTreeSet<_> = received.iter().filter_map(closes_for).collect();
                let calls = received.iter().filter(|r| **r == BrokerRequest::Flatten);
                seen = orders.len() + calls.count();
                seen >= count
            })?;
        ensure(
            seen == count,
            format!("the broker received {seen} flattens, not {count}"),
        )
    }

    /// Whether the plugin leaves a whole flatten to its venue, whose cancels and
    /// closing orders the broker then does not receive one by one. Looks past the
    /// first `before` requests.
    fn venue_flattens(&mut self, before: usize) -> Result<bool, Failure> {
        let broker = &mut *self.broker;
        let mut call = false;
        self.core
            .wait_until("the broker to receive a flatten", || {
                let received = broker.requests_received().split_off(before);
                call = received.contains(&BrokerRequest::Flatten);
                let begun = |r| is_flatten(r) || matches!(r, BrokerRequest::Cancel(_));
                received.iter().any(begun)
            })?;
        Ok(call)
    }

    /// `false` when a stall of this process, and not a late plugin, let the wait for
    /// the cancels run out before the fills; everything is flat again then.
    fn closes_after_its_cancels(&mut self, attempt: usize) -> Result<bool, Failure> {
        let (a, b) = (format!("a{attempt}"), format!("b{attempt}"));
        self.open_position(&a)?;
        let stop = self.protect(&format!("one{attempt}"))?.remove(0);
        self.place_entry(&b)?;
        self.broker.hold(Hold::Cancels, true);
        self.broker.hold(Hold::Position, true);
        let before = self.broker.requests_received().len();
        let in_time = self.core.limits().cancel.saturating_sub(self.core.quiet());
        let (begun, stalled) = (Instant::now(), self.core.stalled());
        let request = self.flatten()?;
        if self.venue_flattens(before)? {
            return Ok(true);
        }
        for id in [&stop, &b] {
            self.at_broker(&BrokerRequest::Cancel(Some(id.clone())))?;
        }
        self.core.listen(self.core.quiet())?;
        let received = self.broker.requests_received().split_off(before);
        // 2 are open: the stop sells 1 of them and the entry buys 2 more.
        self.broker.fill(&stop, Decimal::ONE, self.price(-50));
        self.broker.fill(&b, Self::SIZE, self.price(-10));
        let spent = begun.elapsed();
        let stalled = self.core.stalled().saturating_sub(stalled);
        if spent >= in_time && spent.saturating_sub(stalled) < in_time {
            self.broker.hold(Hold::Cancels, false);
            self.broker.hold(Hold::Position, false);
            self.flatten_result(request)?;
            let shown = |_: &[OrderReport], position: &PositionReport| !position.inferred;
            self.complete_snapshot("after a stall", shown)?;
            self.flatten_all()?;
            return Ok(false);
        }
        ensure(
            !received.iter().any(is_flatten),
            "the flatten closed before its cancels were answered",
        )?;
        self.core.order(&stop, OrderStatus::PartiallyFilled)?;
        self.core.order(&b, OrderStatus::Filled)?;
        self.broker.hold(Hold::Cancels, false);
        self.flatten_result(request)?;
        self.broker.hold(Hold::Position, false);
        let (_, position) = self.complete_snapshot("after the flatten", |orders, _| {
            orders.iter().all(|order| order.status.is_final())
        })?;
        ensure(
            position.net.is_zero(),
            format!("the flatten left a position of {}", position.net),
        )?;
        Ok(true)
    }

    /// Three entries, the first of which the broker received and leaves unanswered.
    fn three_waiting_entries(&mut self) -> Outcome {
        self.broker.hold(Hold::Orders, true);
        for id in ["w1", "w2", "w3"] {
            self.core.send(&self.entry(id))?;
        }
        self.placed("w1")
    }

    /// Flatten, and answer what waited only once the flatten reached the broker.
    fn flatten_while_held(&mut self) -> Outcome {
        let request = self.flatten()?;
        self.closes(1)?;
        self.broker.hold(Hold::Orders, false);
        self.flattened(request, true)?;
        self.net(Decimal::ZERO)
    }

    /// Amend the limit price, the stop price, or neither, given in ticks.
    fn amend(&mut self, id: &str, price: Option<i64>, stop: Option<i64>) -> Result<u64, Failure> {
        let request = self.core.request();
        self.core.send(&HostToPluginMsg::OrderAmend {
            request,
            id: id.to_string(),
            price: price.map(|ticks| self.price(ticks)),
            stop_price: stop.map(|ticks| self.price(ticks)),
            stop_limit: None,
        })?;
        Ok(request)
    }

    fn at_broker(&mut self, request: &BrokerRequest) -> Outcome {
        let broker = &mut *self.broker;
        self.core
            .wait_until(&format!("the broker to receive {request:?}"), || {
                broker.requests_received().contains(request)
            })
    }

    fn placed(&mut self, id: &str) -> Outcome {
        self.at_broker(&BrokerRequest::Place(Some(id.to_string())))
    }

    /// Listen a while, then check that the broker received nothing since `before`.
    fn nothing_since(&mut self, before: &[BrokerRequest], after: &str) -> Outcome {
        self.core.listen(self.core.quiet())?;
        self.unchanged(before, after)
    }

    fn unchanged(&mut self, before: &[BrokerRequest], after: &str) -> Outcome {
        let now = self.broker.requests_received();
        ensure(
            now == before,
            format!("{after} reached the broker: {before:?} became {now:?}"),
        )
    }

    fn foreign_untouched(&mut self) -> Outcome {
        let touched = self.broker.requests_received().iter().any(|request| {
            matches!(
                request,
                BrokerRequest::Amend(None) | BrokerRequest::Cancel(None)
            )
        });
        ensure(!touched, "the plugin touched a foreign order")
    }

    fn snapshot(&mut self) -> Result<(Vec<OrderReport>, PositionReport, bool), Failure> {
        let request = self.core.request();
        let symbol = self.market.symbol.clone();
        self.core
            .send(&HostToPluginMsg::ExecSnapshotRequest { request, symbol })?;
        self.core
            .wait_for("an exec_snapshot", |message| match message {
                PluginToHostMsg::ExecSnapshot {
                    request: answered,
                    orders,
                    position,
                    complete,
                    ..
                } if *answered == request => Some((orders.clone(), position.clone(), *complete)),
                _ => None,
            })
    }

    /// Ask until a snapshot is complete and `ready`.
    fn complete_snapshot(
        &mut self,
        what: &str,
        ready: impl Fn(&[OrderReport], &PositionReport) -> bool,
    ) -> Result<(Vec<OrderReport>, PositionReport), Failure> {
        let deadline = self.core.deadline();
        loop {
            let (orders, position, complete) = self.snapshot()?;
            if complete && ready(&orders, &position) {
                return Ok((orders, position));
            }
            if Instant::now() >= deadline {
                return Err(Failure::Timeout(format!("a complete snapshot {what}")));
            }
            self.core.listen(RETRY)?;
        }
    }

    /// Check a complete snapshot against `(id, status)` rows.
    fn snapshot_names(&mut self, expected: &[(&str, OrderStatus)]) -> Outcome {
        let (orders, _) = self.complete_snapshot("of the session", |_, _| true)?;
        for (id, status) in expected {
            let found = orders
                .iter()
                .find(|order| order.id.as_deref() == Some(*id))
                .map(|order| order.status);
            ensure(
                found == Some(*status),
                format!("the snapshot must list '{id}' as {status:?}, and says {found:?}"),
            )?;
        }
        Ok(())
    }
}

/// The request a closing order was made for, as `flatten-7` and `flatten-7-2` for 7.
fn closes_for(request: &BrokerRequest) -> Option<String> {
    let BrokerRequest::Place(Some(id)) = request else {
        return None;
    };
    let name = id.strip_prefix(FLATTEN_ID_PREFIX)?;
    name.split('-').next().map(str::to_string)
}

/// The venue's own flatten, or a closing order the plugin made for one.
fn is_flatten(request: &BrokerRequest) -> bool {
    *request == BrokerRequest::Flatten || closes_for(request).is_some()
}

fn flatten_id(request: u64) -> String {
    format!("{FLATTEN_ID_PREFIX}{request}")
}

fn is_foreign(order: &OrderReport) -> bool {
    !order.own && order.role != Some(OrderRole::Close) && !order.status.is_final()
}

fn repeated_order_is_sent_once(core: &mut FakeCore, broker: &mut dyn Broker) -> Outcome {
    let mut stage = Stage::open(core, broker)?;
    let entry = stage.entry("a");
    stage.place_entry("a")?;
    stage.core.barrier()?;
    let before = stage.broker.requests_received();
    stage.core.send(&entry)?;
    stage.repeated("a", &[OrderStatus::Working])?;
    stage.nothing_since(&before, "a repeated id")?;

    stage
        .broker
        .fill("a", Stage::SIZE, stage.market.last - stage.market.tick);
    stage.core.order("a", OrderStatus::Filled)?;
    stage.core.barrier()?;
    stage.core.send(&entry)?;
    stage.repeated("a", &[OrderStatus::Filled])?;
    stage.nothing_since(&before, "the id of a filled order")
}

fn unanswered_order_is_never_rejected(core: &mut FakeCore, broker: &mut dyn Broker) -> Outcome {
    let mut stage = Stage::open(core, broker)?;
    let entry = stage.entry("a");
    stage.broker.hold(Hold::Orders, true);
    stage.core.send(&entry)?;
    stage.placed("a")?;
    stage.core.barrier()?;
    let before = stage.broker.requests_received();
    stage.core.send(&entry)?;
    // The broker has it: it may be live, so no final state is true.
    stage.repeated("a", &[OrderStatus::Queued, OrderStatus::Unknown])?;
    stage.nothing_since(&before, "the repeat of an unanswered id")?;
    stage.broker.hold(Hold::Orders, false);
    stage.core.order("a", OrderStatus::Working).map(drop)
}

fn repeated_set_is_a_repeat_as_a_whole(core: &mut FakeCore, broker: &mut dyn Broker) -> Outcome {
    let mut stage = Stage::open(core, broker)?;
    stage.open_position("a")?;
    let ids = stage.protect("one")?;
    stage.core.barrier()?;
    let before = stage.broker.requests_received();
    let (set, _) = stage.set("one", stage.pairs());
    stage.core.send(&set)?;
    for id in &ids {
        stage.repeated(id, &[OrderStatus::Working])?;
    }
    stage.nothing_since(&before, "a repeated set")?;

    if !stage.pairs() {
        return Ok(());
    }
    for (new_id, repeated) in [("new-target", &ids[0]), ("new-stop", &ids[1])] {
        stage.core.send(&stage.partly_repeated("one", new_id))?;
        stage.repeated(repeated, &[OrderStatus::Working])?;
        stage.refused(new_id)?;
    }
    stage.nothing_since(&before, "a set that repeats one id")
}

fn second_set_waits_for_a_live_one(core: &mut FakeCore, broker: &mut dyn Broker) -> Outcome {
    let mut stage = Stage::open(core, broker)?;
    stage.open_position("a")?;
    let first = stage.protect("one")?;
    stage.core.barrier()?;
    let before = stage.broker.requests_received();
    let (set, ids) = stage.set("two", stage.pairs());
    stage.core.send(&set)?;
    for id in &ids {
        stage.refused(id)?;
    }
    stage.nothing_since(&before, "a second set")?;
    for id in &first {
        // A venue may cancel the second of a linked pair itself.
        stage.cancel(id)?;
        stage.core.order(id, OrderStatus::Cancelled)?;
    }

    stage.broker.hold(Hold::Orders, true);
    let (set, ids) = stage.set("three", stage.pairs());
    stage.core.send(&set)?;
    for id in &ids {
        stage.placed(id)?;
    }
    stage.broker.link(false);
    stage.link(false)?;
    stage.broker.link(true);
    stage.link(true)?;
    let (set, ids) = stage.set("four", stage.pairs());
    stage.core.send(&set)?;
    stage.placed(&ids[0])
}

fn cancel_passes_waiting_entries(core: &mut FakeCore, broker: &mut dyn Broker) -> Outcome {
    let mut stage = Stage::open(core, broker)?;
    stage.place_entry("a")?;
    stage.three_waiting_entries()?;
    let request = stage.cancel("a")?;
    stage.at_broker(&BrokerRequest::Cancel(Some("a".to_string())))?;
    stage.result(request, true)?;
    stage.core.order("a", OrderStatus::Cancelled)?;

    stage.core.barrier()?;
    stage.core.listen(stage.core.quiet())?;
    let w3 = BrokerRequest::Place(Some("w3".to_string()));
    if stage.broker.requests_received().contains(&w3) {
        // This plugin queues nothing, and its venue may cancel only what it answered.
        stage.broker.hold(Hold::Orders, false);
        stage.core.order("w3", OrderStatus::Working)?;
        let request = stage.cancel("w3")?;
        stage.result(request, true)?;
        return stage.dropped("w3");
    }
    let request = stage.cancel("w3")?;
    stage.result(request, true)?;
    stage.dropped("w3")?;
    let before = stage.broker.requests_received().len();
    stage.broker.hold(Hold::Orders, false);
    for id in ["w1", "w2"] {
        stage.core.order(id, OrderStatus::Working)?;
    }
    stage.core.listen(stage.core.quiet())?;
    let later = stage.broker.requests_received().split_off(before);
    ensure(
        !later.contains(&w3),
        "a cancelled order reached the broker later",
    )
}

fn flatten_passes_waiting_entries(core: &mut FakeCore, broker: &mut dyn Broker) -> Outcome {
    let mut stage = Stage::open(core, broker)?;
    stage.open_position("a")?;
    stage.three_waiting_entries()?;
    stage.flatten_while_held()?;
    stage.core.listen(stage.core.quiet())?;
    let received = stage.broker.requests_received();
    let later = received
        .iter()
        .skip_while(|request| !is_flatten(request) && !matches!(request, BrokerRequest::Cancel(_)))
        .any(|request| matches!(request, BrokerRequest::Place(_)) && !is_flatten(request));
    ensure(
        !later,
        "a queued order reached the broker after the flatten",
    )?;
    for id in ["w1", "w2", "w3"] {
        // One the broker had not answered may outlive the 2 s for its cancel.
        if !received.contains(&BrokerRequest::Place(Some(id.to_string()))) {
            stage.dropped(id)?;
        }
    }
    Ok(())
}

fn closes_are_never_queued(core: &mut FakeCore, broker: &mut dyn Broker) -> Outcome {
    let mut stage = Stage::open(core, broker)?;
    stage.open_position("a")?;
    stage.three_waiting_entries()?;
    let mut close = stage.limit("c", OrderRole::Close, OrderSide::Sell, 10);
    stage.core.send(&close)?;
    stage.placed("c")?;
    stage.broker.hold(Hold::Orders, false);
    for id in ["w1", "w2", "w3", "c"] {
        stage.core.order(id, OrderStatus::Working)?;
    }

    stage.broker.link(false);
    stage.link(false)?;
    let before = stage.broker.requests_received();
    if let HostToPluginMsg::OrderPlace(order) = &mut close {
        order.id = "d".to_string();
    }
    stage.core.send(&close)?;
    stage.refused("d")?;
    let request = stage.flatten()?;
    stage.flattened(request, false)?;
    stage.broker.link(true);
    stage.link(true)?;
    stage.nothing_since(&before, "an exit refused without a link")
}

fn blocked_entries_keep_exits(core: &mut FakeCore, broker: &mut dyn Broker) -> Outcome {
    let mut stage = Stage::open(core, broker)?;
    stage.open_position("a")?;
    stage.place_entry("b")?;
    stage.broker.block_entries();
    stage
        .core
        .wait_for("entries: blocked", |message| match message {
            PluginToHostMsg::ExecStatus {
                entries: EntryGate::Blocked,
                ..
            } => Some(()),
            _ => None,
        })?;
    let before = stage.broker.requests_received();
    stage.core.send(&stage.entry("c"))?;
    stage.refused("c")?;
    stage.core.send(&stage.entry("b"))?;
    stage.repeated("b", &[OrderStatus::Working])?;
    stage.nothing_since(&before, "a blocked entry or a repeat")?;

    let request = stage.amend("b", Some(-11), None)?;
    stage.result(request, true)?;
    stage.at_broker(&BrokerRequest::Amend(Some("b".to_string())))?;
    stage.protect("one")?;
    stage
        .core
        .send(&stage.limit("d", OrderRole::Close, OrderSide::Sell, 10))?;
    stage.core.order("d", OrderStatus::Working)?;
    let request = stage.cancel("b")?;
    stage.result(request, true)?;
    stage.core.order("b", OrderStatus::Cancelled)?;
    stage.flatten_all().map(drop)
}

fn end_of_file_sends_nothing(core: &mut FakeCore, broker: &mut dyn Broker) -> Outcome {
    leaves_the_broker_alone(core, broker, Goodbye::EndOfFile)
}

fn shutdown_sends_nothing(core: &mut FakeCore, broker: &mut dyn Broker) -> Outcome {
    leaves_the_broker_alone(core, broker, Goodbye::Shutdown)
}

/// Leave with a position, its protection and unanswered entries.
fn leaves_the_broker_alone(
    core: &mut FakeCore,
    broker: &mut dyn Broker,
    goodbye: Goodbye,
) -> Outcome {
    let mut stage = Stage::open(core, broker)?;
    stage.open_position("a")?;
    stage.protect("one")?;
    stage.three_waiting_entries()?;
    // What the plugin sent before it was told to leave may still be on its way.
    stage.core.barrier()?;
    stage.core.listen(stage.core.quiet())?;
    let before = stage.broker.requests_received();
    stage.core.leave(goodbye)?;
    stage.broker.hold(Hold::Orders, false);
    thread::sleep(stage.core.quiet());
    stage.unchanged(&before, "something after the core left")
}

fn restart_keeps_ids(core: &mut FakeCore, broker: &mut dyn Broker) -> Outcome {
    let mut stage = Stage::open(core, broker)?;
    stage.open_position("a")?;
    let ids = stage.protect("one")?;
    stage.place_entry("b")?;
    stage.broker.fill("b", Decimal::ONE, stage.price(-10));
    stage.core.order("b", OrderStatus::PartiallyFilled)?;
    let before = stage.broker.requests_received();

    stage.core.restart()?;
    stage.watch()?;
    let mut expected = vec![
        ("a", OrderStatus::Filled),
        ("b", OrderStatus::PartiallyFilled),
    ];
    expected.extend(ids.iter().map(|id| (id.as_str(), OrderStatus::Working)));
    stage.snapshot_names(&expected)?;
    stage.core.send(&stage.entry("b"))?;
    stage.nothing_since(&before, "an id repeated after a restart")?;
    stage.repeated("b", &[OrderStatus::PartiallyFilled])?;
    if stage.pairs() {
        stage
            .core
            .send(&stage.partly_repeated("one", "new-target"))?;
        let new = stage.answer("new-target")?.status;
        ensure(
            new == OrderStatus::Unknown,
            format!("after a restart 'new-target' must be unknown, and is {new:?}"),
        )?;
        stage.nothing_since(&before, "a set partly repeated after a restart")?;
    }
    let request = stage.cancel("b")?;
    stage.at_broker(&BrokerRequest::Cancel(Some("b".to_string())))?;
    stage.result(request, true)
}

fn snapshot_lists_final_orders(core: &mut FakeCore, broker: &mut dyn Broker) -> Outcome {
    let mut stage = Stage::open(core, broker)?;
    stage.open_position("a")?;
    stage.place_entry("b")?;
    let request = stage.cancel("b")?;
    stage.result(request, true)?;
    stage.place_entry("c")?;
    stage.protect("one")?;
    let (second, refused) = stage.set("two", stage.pairs());
    stage.core.send(&second)?;
    stage.refused(&refused[0])?;
    stage.snapshot_names(&[
        ("a", OrderStatus::Filled),
        ("b", OrderStatus::Cancelled),
        ("c", OrderStatus::Working),
        ("one-stop", OrderStatus::Working),
        ("two-stop", OrderStatus::Rejected),
    ])
}

fn foreign_order_is_left_alone(core: &mut FakeCore, broker: &mut dyn Broker) -> Outcome {
    let mut stage = Stage::open(core, broker)?;
    stage.broker.place_foreign();
    let listed = |orders: &[OrderReport]| orders.iter().any(is_foreign);
    stage.complete_snapshot("with the foreign order", |orders, _| listed(orders))?;
    stage.open_position("a")?;
    stage.place_entry("b")?;
    stage.foreign_untouched()?;
    let left = stage.flatten_all()?;
    stage.core.order("b", OrderStatus::Cancelled)?;
    let (orders, _) = stage.complete_snapshot("after the flatten", |_, _| true)?;
    if stage.core.execution().flatten_cancels == FlattenCancels::All {
        return ensure(!listed(&orders), "the flatten left a foreign order");
    }
    ensure(listed(&orders), "the flatten reached a foreign order")?;
    ensure(listed(&left), "the flatten did not name the foreign order")?;
    stage.foreign_untouched()
}

fn flatten_runs_once_per_request(core: &mut FakeCore, broker: &mut dyn Broker) -> Outcome {
    let mut stage = Stage::open(core, broker)?;
    stage.open_position("a")?;
    // The second arrives while the first may still be running.
    let request = stage.flatten()?;
    stage.send_flatten(request)?;
    stage.flattened(request, true)?;
    stage.core.barrier()?;
    stage.core.listen(stage.core.quiet())?;
    stage.closes(1)?;
    stage.net(Decimal::ZERO)?;
    stage.open_position("b")?;
    let before = stage.broker.requests_received();
    stage.send_flatten(request)?;
    stage
        .core
        .wait_for("the repeated flatten_result", |message| match message {
            PluginToHostMsg::FlattenResult { request: again, .. } if *again == request => Some(()),
            _ => None,
        })?;
    stage.nothing_since(&before, "a repeated flatten request")?;
    stage.flatten_all().map(drop)
}

fn flatten_is_per_symbol(core: &mut FakeCore, broker: &mut dyn Broker) -> Outcome {
    let mut stage = Stage::open(core, broker)?;
    let first = stage.market.symbol.clone();
    stage.open_position("a")?;
    stage.protect("one")?;
    stage.broker.hold(Hold::Cancels, true);
    let running = stage.flatten()?;

    stage.market.symbol = stage.market.other.clone();
    let symbol = stage.market.symbol.clone();
    stage.core.send(&HostToPluginMsg::ExecWatch { symbol })?;
    stage.open_position("b")?;
    stage.flatten_all()?;
    stage.broker.hold(Hold::Cancels, false);
    stage.flattened(running, true)?;
    stage.core.position(&first, Decimal::ZERO)
}

fn flatten_closes_what_is_open_after_its_cancels(
    core: &mut FakeCore,
    broker: &mut dyn Broker,
) -> Outcome {
    let mut stage = Stage::open(core, broker)?;
    for attempt in 1..=ATTEMPTS {
        if stage.closes_after_its_cancels(attempt)? {
            return Ok(());
        }
    }
    Err(Failure::TooSlow)
}

fn flatten_waits_two_seconds_for_its_cancels(
    core: &mut FakeCore,
    broker: &mut dyn Broker,
) -> Outcome {
    let mut stage = Stage::open(core, broker)?;
    let wait = stage.core.limits().cancel;
    stage.open_position("a")?;
    let ids = stage.protect("one")?;
    stage.broker.hold(Hold::Cancels, true);
    let begun = Instant::now();
    let mut pressed = vec![stage.flatten()?];
    if stage.venue_flattens(0)? {
        return Ok(());
    }
    // Pressed again until one closes. A wait that began again with each press would
    // never end, so a healthy plugin has `wait` three times over to spare. A press
    // the plugin handled before `wait` had passed replaced every one before it; on
    // a machine too slow for that, a plugin that replaces nothing is not caught.
    // Nor is, on any machine, a close less than one pause too early.
    let mut handled = 0;
    loop {
        stage.core.listen(wait.mul_f64(0.3))?;
        if stage.broker.requests_received().iter().any(is_flatten) {
            break;
        }
        if begun.elapsed() >= wait * 4 {
            stage.closes(1)?;
            return ensure(
                false,
                "the flatten began its wait again when it replaced another",
            );
        }
        pressed.push(stage.flatten()?);
        stage.core.barrier()?;
        if begun.elapsed() < wait {
            handled = pressed.len() - 1;
        }
    }
    ensure(
        begun.elapsed() >= wait,
        "the flatten closed before its cancels were answered",
    )?;
    stage.closes(1)?;
    let received = stage.broker.requests_received();
    let closer = received.iter().find_map(closes_for).unwrap_or_default();
    let closer = pressed.iter().position(|r| r.to_string() == closer);
    let Some(closer) = closer.filter(|closer| *closer >= handled) else {
        return ensure(false, "a flatten closed after a later one replaced it");
    };
    for request in &pressed[..closer] {
        stage.flattened(*request, false)?;
    }
    let left = stage.flattened(pressed[closer], true)?;
    ensure(
        left.iter().any(|order| order.id.as_ref() == Some(&ids[0])),
        "the flatten did not name the stop whose cancel is unanswered",
    )?;
    stage.core.listen(stage.core.quiet())?;
    stage.closes(1)?;
    stage.net(Decimal::ZERO)
}

fn flatten_cancels_a_resting_close(core: &mut FakeCore, broker: &mut dyn Broker) -> Outcome {
    let mut stage = Stage::open(core, broker)?;
    stage.open_position("a")?;
    stage.broker.hold(Hold::Closes, true);
    let request = stage.flatten()?;
    if stage.venue_flattens(0)? {
        return Ok(());
    }
    let left = stage.flattened(request, true)?;
    let id = flatten_id(request);
    ensure(
        left.iter().any(|order| order.id.as_ref() == Some(&id)),
        "the flatten did not name its resting close",
    )?;
    stage.broker.fill(&id, Decimal::ONE, stage.price(0));
    stage.net(Decimal::ONE)?;
    stage.broker.hold(Hold::Closes, false);
    let request = stage.flatten()?;
    let broker = &mut *stage.broker;
    // The rest may be in the same order or, when the close was split, in another.
    stage
        .core
        .wait_until("the broker to receive Cancel of the resting close", || {
            let received = broker.requests_received();
            received.iter().any(|request| match request {
                BrokerRequest::Cancel(Some(other)) => other.starts_with(&id),
                _ => false,
            })
        })?;
    stage.flattened(request, true)?;
    stage.net(Decimal::ZERO)
}

fn flatten_order_keeps_its_id(core: &mut FakeCore, broker: &mut dyn Broker) -> Outcome {
    let mut stage = Stage::open(core, broker)?;
    stage.open_position("a")?;
    let request = stage.flatten()?;
    let id = flatten_id(request);
    let report = stage.core.order(&id, OrderStatus::Filled)?;
    ensure(
        !report.own && report.role == Some(OrderRole::Close),
        format!("'{id}' must be own: false and role close: {report:?}"),
    )?;
    stage.flattened(request, true)?;
    stage.core.restart()?;
    stage.watch()?;
    stage.snapshot_names(&[(id.as_str(), OrderStatus::Filled)])
}

fn unanswered_close_is_unknown(core: &mut FakeCore, broker: &mut dyn Broker) -> Outcome {
    let mut stage = Stage::open(core, broker)?;
    stage.open_position("a")?;
    stage.broker.hold(Hold::Orders, true);
    let request = stage.flatten()?;
    let id = flatten_id(request);
    // Nothing settles whether an unanswered close counts as sent.
    let (_, left) = stage.flatten_result(request)?;
    let listed = left.iter().find(|order| order.id.as_ref() == Some(&id));
    let status = listed.map(|order| order.status);
    ensure(
        status == Some(OrderStatus::Unknown),
        format!("the unanswered '{id}' must be listed as unknown, and is {status:?}"),
    )?;
    stage.core.order(&id, OrderStatus::Unknown)?;
    stage.broker.hold(Hold::Orders, false);
    stage.core.order(&id, OrderStatus::Filled)?;
    stage.net(Decimal::ZERO)
}

fn lagging_position_is_said(core: &mut FakeCore, broker: &mut dyn Broker) -> Outcome {
    let mut stage = Stage::open(core, broker)?;
    stage.open_position("a")?;
    stage.broker.hold(Hold::Position, true);
    stage
        .core
        .send(&stage.limit("c", OrderRole::Close, OrderSide::Sell, 10))?;
    stage.core.order("c", OrderStatus::Working)?;
    stage.broker.fill("c", Stage::SIZE, stage.price(10));
    stage.core.order("c", OrderStatus::Filled)?;
    let (_, position, _) = stage.snapshot()?;
    ensure(
        position.net.is_zero() || position.inferred,
        "a position without a reported fill is not inferred",
    )?;
    let request = stage.flatten()?;
    stage.flattened(request, false)?;
    stage.broker.hold(Hold::Position, false);
    stage.complete_snapshot("with the broker's position", |_, position| {
        !position.inferred
    })?;
    stage.flatten_all().map(drop)
}

fn amend_keeps_omitted_prices(core: &mut FakeCore, broker: &mut dyn Broker) -> Outcome {
    let mut stage = Stage::open(core, broker)?;
    // Only a stop with a limit has two prices, so only there can one be omitted.
    let two_prices = stage.core.execution().stops == StopStyle::Limit;
    let (request, old, moved, kept) = if two_prices {
        let mut entry = stage.entry("a");
        if let HostToPluginMsg::OrderPlace(order) = &mut entry {
            order.kind = OrderKind::Stop;
            order.price = None;
            order.stop_price = Some(stage.price(100));
            order.stop_limit = Some(stage.price(110));
        }
        stage.core.send(&entry)?;
        stage.core.order("a", OrderStatus::Working)?;
        let request = stage.amend("a", None, Some(101))?;
        let old = (Some(stage.price(100)), Some(stage.price(110)));
        (request, old, Some(stage.price(101)), old.1)
    } else {
        stage.place_entry("a")?;
        let request = stage.amend("a", Some(-11), None)?;
        let old = (None, Some(stage.price(-10)));
        (request, old, None, Some(stage.price(-11)))
    };
    stage.result(request, true)?;
    let report = stage
        .core
        .wait_for("a report with the new price", |message| match message {
            PluginToHostMsg::OrderReport(report)
                if report.id.as_deref() == Some("a")
                    && (report.stop_price, report.price) != old =>
            {
                Some(report.clone())
            }
            _ => None,
        })?;
    ensure(
        (report.stop_price, report.price, report.quantity) == (moved, kept, Stage::SIZE),
        format!(
            "the amend must leave stop {moved:?} and limit {kept:?}, and left {:?} and {:?}",
            report.stop_price, report.price
        ),
    )?;

    let before = stage.broker.requests_received();
    let request = stage.amend("a", None, None)?;
    stage.result(request, false)?;
    stage.nothing_since(&before, "an amend without a price")
}

fn linked_exits_match_the_declaration(core: &mut FakeCore, broker: &mut dyn Broker) -> Outcome {
    let mut stage = Stage::open(core, broker)?;
    stage.open_position("a")?;
    if stage.pairs() {
        let ids = stage.protect("one")?;
        stage.broker.fill(&ids[1], Stage::SIZE, stage.price(40));
        stage.core.order(&ids[1], OrderStatus::Filled)?;
        stage.core.order(&ids[0], OrderStatus::Cancelled)?;
        return stage.net(Decimal::ZERO);
    }
    let before = stage.broker.requests_received();
    let (pair, ids) = stage.set("one", true);
    stage.core.send(&pair)?;
    for id in &ids {
        stage.refused(id)?;
    }
    stage.nothing_since(&before, "a pair the plugin cannot link")
}

fn lost_link_is_said(core: &mut FakeCore, broker: &mut dyn Broker) -> Outcome {
    let mut stage = Stage::open(core, broker)?;
    stage.broker.hold(Hold::Orders, true);
    stage.core.send(&stage.entry("a"))?;
    stage.placed("a")?;
    stage.broker.link(false);
    stage.link(false)?;
    let (orders, _, complete) = stage.snapshot()?;
    ensure(!complete, "a snapshot without a link says complete: true")?;
    // An incomplete snapshot may leave the order out; listed, it is unknown.
    let listed = orders.iter().find(|order| order.id.as_deref() == Some("a"));
    let status = listed.map(|order| order.status);
    ensure(
        matches!(status, None | Some(OrderStatus::Unknown)),
        format!("an unanswered order without a link is unknown, not {status:?}"),
    )?;
    stage.core.send(&stage.entry("a"))?;
    stage.repeated("a", &[OrderStatus::Unknown])
}

fn refused_line_is_answered(core: &mut FakeCore, broker: &mut dyn Broker) -> Outcome {
    let mut stage = Stage::open(core, broker)?;
    stage.place_entry("a")?;
    let before = stage.broker.requests_received();
    let (amend, flatten) = (stage.core.request(), stage.core.request());
    let symbol = stage.market.symbol.clone();
    // A price and a quantity as JSON numbers, and a line that names nothing.
    stage.core.send_line(&format!(
        r#"{{"type":"order_amend","request":{amend},"id":"a","price":5}}"#
    ))?;
    stage.result(amend, false)?;
    stage.core.send_line(&format!(
        r#"{{"type":"flatten","request":{flatten},"symbol":5}}"#
    ))?;
    stage.flattened(flatten, false)?;
    stage.core.send_line(&format!(
        r#"{{"type":"order_place","id":"b","symbol":"{symbol}","side":"buy","kind":"market","role":"entry","quantity":2}}"#
    ))?;
    stage.refused("b")?;
    stage.core.send_line("{}")?;
    stage.nothing_since(&before, "a refused line")?;
    stage.place_entry("c")
}
