//! One scenario per rule of the execution section of `docs/plugins/PROTOCOL.md`.
//!
//! A scenario judges the plugin by what reached the broker, read through
//! [`Broker`], and by what the plugin told the core. It passes only after it saw
//! everything the rule asks for; a deadline that passes is a [`Failure`].
//!
//! A [`Run::Core`] scenario sends only through its [`Driver`], but for a `ping`.

use std::collections::BTreeSet;
use std::thread;
use std::time::{Duration, Instant};

use quantick_plugin_protocol::{
    Decimal, EntryGate, FLATTEN_ID_PREFIX, FlattenCancels, HostToPluginMsg, OrderKind, OrderReport,
    OrderRole, OrderSide, OrderStatus, PluginExecution, PluginToHostMsg, PositionReport,
    ProtectPlace, StopStyle,
};

use crate::driver::{Driver, ENTRY_SIZE};
use crate::fake_core::{FakeCore, limit_order};
use crate::session::{Failure, Goodbye, TICK, now_ms};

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

impl Market {
    /// The price `ticks` from the last one.
    #[must_use]
    pub fn price(&self, ticks: i64) -> Decimal {
        self.last + self.tick * Decimal::from(ticks)
    }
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
    pub run: Run,
}

/// How a scenario runs, on a plugin just launched and a broker with an empty book.
#[derive(Debug, Clone, Copy)]
pub enum Run {
    /// A correct core can produce this sequence, so any driver can take it.
    Core(fn(&mut dyn Driver, &mut dyn Broker) -> Result<(), Failure>),
    /// It repeats an id or a request, sends what a core must hold back, or needs a
    /// message no [`Driver`] call sends, so only the fake core can.
    Raw(fn(&mut FakeCore, &mut dyn Broker) -> Result<(), Failure>),
}

impl Scenario {
    /// Run it with the fake core.
    ///
    /// # Errors
    ///
    /// Returns the rule the plugin broke, or the wait that ran out.
    pub fn check(&self, core: &mut FakeCore, broker: &mut dyn Broker) -> Result<(), Failure> {
        match self.run {
            Run::Core(run) => run(core, broker),
            Run::Raw(run) => run(core, broker),
        }
    }
}

macro_rules! scenarios {
    ($($name:ident $kind:ident $rule:literal,)*) => {
        /// Every scenario.
        pub const ALL: &[Scenario] = &[$(Scenario {
            name: stringify!($name),
            rule: $rule,
            run: Run::$kind($name),
        }),*];
    };
}

scenarios! {
    repeated_order_is_sent_once Raw "rule 1: an id reaches the broker at most once",
    unanswered_order_is_never_rejected Raw "rule 1: a repeat is not rejected while the first send may be live",
    repeated_set_is_a_repeat_as_a_whole Raw "rule 1: a protective set that repeats either id sends nothing, and says what became of the new id",
    second_set_waits_for_a_live_one Raw "rules 8 and 9: a new set is refused while an earlier one is live, not while it is unknown",
    cancel_passes_waiting_entries Core "rules 3 and 10: a cancel is never queued behind an entry, and drops a queued one",
    flatten_passes_waiting_entries Core "rules 3 and 11: a flatten is never queued behind an entry, and drops queued ones",
    closes_are_never_queued Raw "rule 10: a close and a flatten are sent at once or refused, and never sent later",
    blocked_entries_keep_exits Raw "rules 1, 4 and 8: blocked entries still cancel, amend, protect, close and flatten",
    end_of_file_sends_nothing Core "rule 5: at end of file, send nothing more and exit",
    shutdown_sends_nothing Core "rule 5: at shutdown, send nothing more and exit",
    restart_keeps_ids Raw "rules 1, 2 and 5: a restarted plugin still knows the core's orders, and leaving keeps a protective set",
    snapshot_lists_final_orders Raw "a snapshot lists the final orders of the session, refused ones included, and its position, like a flatten, the fill of a close",
    foreign_order_is_left_alone Core "rules 6 and 12: a foreign order is own: false; a flatten cancels it when declared, or names it",
    flatten_runs_once_per_request Raw "rule 11: each new request is carried out, and a repeated one only answered again",
    flatten_is_per_symbol Core "rule 11: a flatten of one symbol does not touch that of another",
    flatten_closes_what_is_open_after_its_cancels Core "rule 11: a flatten waits for its cancels and counts the fills seen by then",
    flatten_counts_the_fills_of_a_stop Raw "rule 11: a flatten also waits for the cancels of a protective set, and counts its fills",
    flatten_names_a_stop_still_live Raw "rules 11 and 12: a flatten closes without the answer to the cancel of a stop, and names the stop",
    flatten_waits_two_seconds_for_its_cancels Core "rule 11: a flatten closes 2 s after the first one it replaced, and the replaced one closes nothing",
    flatten_cancels_a_resting_close Core "rules 6 and 11: a later flatten cancels the closing order of an earlier one",
    flatten_order_keeps_its_id Core "rules 2 and 12: the closing order is own: false, role close, flatten-<request>, after a restart too",
    unanswered_close_is_unknown Core "rule 12: an unanswered closing order is reported unknown, and the flatten answered, within 6 s",
    lagging_position_is_said Core "a position includes every fill reported, or is inferred; flat by inference is not sent: true",
    amend_keeps_omitted_prices Raw "an amend changes the prices it carries, and carries at least one",
    linked_exits_match_the_declaration Raw "a pair is linked, or refused without linked_exits",
    lost_link_is_said Raw "rule 7: without a link, unknown is said and nothing is guessed",
    refused_line_is_answered Raw "a line that cannot be read is answered when it names an id or a request, and the session goes on",
}

type Outcome = Result<(), Failure>;

fn ensure(kept: bool, broken: impl Into<String>) -> Outcome {
    if kept {
        return Ok(());
    }
    Err(Failure::Broken(broken.into()))
}

/// A session watching the broker's symbol, and the moves scenarios share.
struct Stage<'a, D: Driver + ?Sized> {
    core: &'a mut D,
    broker: &'a mut dyn Broker,
    market: Market,
    /// The first message that arrived after the last send.
    mark: usize,
}

/// What every driver can do.
impl<'a, D: Driver + ?Sized> Stage<'a, D> {
    fn open(core: &'a mut D, broker: &'a mut dyn Broker) -> Result<Self, Failure> {
        let market = broker.market();
        let mut stage = Self {
            core,
            broker,
            market,
            mark: 0,
        };
        stage.begin()?;
        Ok(stage)
    }

    /// What comes first in every session.
    fn begin(&mut self) -> Outcome {
        self.link(true)?;
        self.complete_snapshot("at the start", |_, _| true)
            .map(drop)
    }

    fn restart(&mut self) -> Outcome {
        self.core.restart()?;
        self.mark = 0;
        self.begin()
    }

    fn quiet(&self) -> Duration {
        self.core.session().quiet()
    }

    fn execution(&self) -> &PluginExecution {
        self.core.session().execution()
    }

    fn price(&self, ticks: i64) -> Decimal {
        self.market.price(ticks)
    }

    /// Before each send: later waits look at what arrives from here on.
    fn mark(&mut self) -> Outcome {
        while self.core.session_mut().pump(Duration::ZERO)? {}
        self.core.pump(now_ms())?;
        self.mark = self.core.session().messages().len();
        Ok(())
    }

    fn tick(&mut self, deadline: Instant, what: &str) -> Outcome {
        if Instant::now() >= deadline {
            return Err(Failure::Timeout(what.to_string()));
        }
        self.core.session_mut().pump(TICK)?;
        self.core.pump(now_ms())
    }

    /// Wait for a message since the last send that `pick` accepts.
    fn wait_for<T>(
        &mut self,
        what: &str,
        pick: impl FnMut(&PluginToHostMsg) -> Option<T>,
    ) -> Result<T, Failure> {
        let deadline = self.core.session().deadline();
        self.wait_from(self.mark, deadline, what, pick)
    }

    /// Wait for a message `pick` accepts, from number `next` of the session on.
    fn wait_from<T>(
        &mut self,
        mut next: usize,
        deadline: Instant,
        what: &str,
        mut pick: impl FnMut(&PluginToHostMsg) -> Option<T>,
    ) -> Result<T, Failure> {
        loop {
            while let Some(message) = self.core.session().messages().get(next) {
                next += 1;
                if let Some(found) = pick(message) {
                    return Ok(found);
                }
            }
            self.tick(deadline, what)?;
        }
    }

    /// Wait until `ready` holds at the broker.
    fn wait_until(
        &mut self,
        what: &str,
        mut ready: impl FnMut(&mut dyn Broker) -> bool,
    ) -> Outcome {
        let deadline = self.core.session().deadline();
        while !ready(&mut *self.broker) {
            self.tick(deadline, what)?;
        }
        Ok(())
    }

    /// Wait until the newest message that `pick` accepts is `ready`, and return it.
    fn newest<T>(
        &mut self,
        what: &str,
        pick: impl Fn(&PluginToHostMsg) -> Option<T>,
        ready: impl Fn(&T) -> bool,
    ) -> Result<T, Failure> {
        let deadline = self.core.session().deadline();
        loop {
            let messages = self.core.session().messages();
            if let Some(found) = messages.iter().rev().find_map(&pick).filter(&ready) {
                return Ok(found);
            }
            self.tick(deadline, what)?;
        }
    }

    /// Wait until the newest report on `id` has this status, and return it.
    fn order(&mut self, id: &str, status: OrderStatus) -> Result<OrderReport, Failure> {
        self.newest(
            &format!("order '{id}' to be reported {status:?}"),
            |message| report_on(id, message),
            |report| report.status == status,
        )
    }

    /// Wait until the newest position on `symbol` is `net`.
    fn position(&mut self, symbol: &str, net: Decimal) -> Outcome {
        let pick = |message: &PluginToHostMsg| match message {
            PluginToHostMsg::PositionReport(position) if position.symbol == symbol => {
                Some(position.net)
            }
            _ => None,
        };
        self.newest(&format!("a position of {net}"), pick, |now| *now == net)
            .map(drop)
    }

    /// Wait until the newest position on the symbol of the stage is `net`.
    fn net(&mut self, net: Decimal) -> Outcome {
        let symbol = self.market.symbol.clone();
        self.position(&symbol, net)
    }

    /// Wait until the plugin has handled everything sent so far.
    fn barrier(&mut self) -> Outcome {
        self.mark()?;
        // Counted down from the top, away from the numbers of a driver's own pings.
        let seq = u64::MAX - self.mark as u64;
        self.core
            .session_mut()
            .send(&HostToPluginMsg::Ping { seq })?;
        self.wait_for("a pong", |message| {
            (*message == PluginToHostMsg::Pong { seq }).then_some(())
        })
    }

    /// Listen for this long. Only a check that nothing more happened, or the pause
    /// before a question is asked again, may wait a fixed time.
    fn listen(&mut self, time: Duration) -> Outcome {
        let until = Instant::now() + time;
        loop {
            let left = until.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return Ok(());
            }
            self.core.session_mut().pump(left.min(TICK))?;
            self.core.pump(now_ms())?;
        }
    }

    fn link(&mut self, up: bool) -> Outcome {
        self.wait_for(&format!("exec_link up: {up}"), |message| match message {
            PluginToHostMsg::ExecLink { up: now, .. } if *now == up => Some(()),
            _ => None,
        })
    }

    fn enter(&mut self, side: OrderSide, ticks: i64) -> Result<String, Failure> {
        self.mark()?;
        self.core.enter(side, ticks)
    }

    /// Enter, and see the order working.
    fn resting(&mut self, side: OrderSide, ticks: i64) -> Result<String, Failure> {
        let id = self.enter(side, ticks)?;
        self.order(&id, OrderStatus::Working)?;
        Ok(id)
    }

    /// Enter and fill, for a long position of [`ENTRY_SIZE`].
    fn open_position(&mut self) -> Result<String, Failure> {
        let id = self.resting(OrderSide::Buy, -10)?;
        self.broker.fill(&id, ENTRY_SIZE, self.price(-10));
        self.order(&id, OrderStatus::Filled)?;
        self.net(ENTRY_SIZE)?;
        Ok(id)
    }

    /// Sell the whole position by the resting order `id` while the broker's own
    /// number lags.
    fn sold_while_position_lags(&mut self, id: &str) -> Outcome {
        self.broker.hold(Hold::Position, true);
        self.broker.fill(id, ENTRY_SIZE, self.price(10));
        self.order(id, OrderStatus::Filled)?;
        let (_, position, _) = self.snapshot()?;
        ensure(
            position.net.is_zero() || position.inferred,
            "a position without a reported fill is not inferred",
        )
    }

    /// The first report on `id` since the last send.
    fn answer(&mut self, id: &str) -> Result<OrderReport, Failure> {
        self.wait_for(&format!("a new report on '{id}'"), |message| {
            report_on(id, message)
        })
    }

    /// An order cancelled before anything of it traded.
    fn dropped(&mut self, id: &str) -> Outcome {
        let report = self.order(id, OrderStatus::Cancelled)?;
        ensure(
            report.filled.is_zero(),
            format!("'{id}' was dropped with {} filled", report.filled),
        )
    }

    fn result(&mut self, request: u64, expected: bool) -> Outcome {
        let ok = self.wait_for(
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
        self.mark()?;
        self.core.cancel(id)
    }

    fn flatten(&mut self) -> Result<u64, Failure> {
        self.mark()?;
        self.core.flatten()
    }

    fn halt(&mut self) -> Result<u64, Failure> {
        self.mark()?;
        self.core.halt()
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
        let session = self.core.session();
        let deadline = Instant::now() + session.limits().flatten + GRACE;
        let deadline = deadline.min(session.deadline());
        // The whole session: the answer may be older than the last send.
        self.wait_from(0, deadline, "a flatten_result", |message| match message {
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
        let mut seen = 0;
        self.wait_until("the broker to receive a flatten", |broker| {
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
        let mut call = false;
        self.wait_until(
            "the broker to receive the first request of a flatten",
            |broker| {
                let received = broker.requests_received().split_off(before);
                call = received.contains(&BrokerRequest::Flatten);
                let begun = |r| is_flatten(r) || matches!(r, BrokerRequest::Cancel(_));
                received.iter().any(begun)
            },
        )?;
        Ok(call)
    }

    /// `false` when a stall of this process, and not a late plugin, let the wait for
    /// the cancels run out before the fills; everything is flat again then.
    fn closes_after_its_cancels(
        &mut self,
        attempt: usize,
        sell: impl Fn(&mut Self, usize) -> Result<(String, i64), Failure>,
    ) -> Result<bool, Failure> {
        self.open_position()?;
        let (sell, ticks) = sell(self, attempt)?;
        let buy = self.resting(OrderSide::Buy, -10)?;
        self.broker.hold(Hold::Cancels, true);
        self.broker.hold(Hold::Position, true);
        let before = self.broker.requests_received().len();
        let in_time = self.core.session().limits().cancel;
        let in_time = in_time.saturating_sub(self.quiet());
        let (begun, stalled) = (Instant::now(), self.core.session().stalled());
        let request = self.flatten()?;
        if self.venue_flattens(before)? {
            return Ok(true);
        }
        for id in [&sell, &buy] {
            self.at_broker(&BrokerRequest::Cancel(Some(id.clone())))?;
        }
        self.listen(self.quiet())?;
        let received = self.broker.requests_received().split_off(before);
        // 2 are open: 1 of them is sold, and 2 more are bought.
        self.broker.fill(&sell, Decimal::ONE, self.price(ticks));
        self.broker.fill(&buy, ENTRY_SIZE, self.price(-10));
        let spent = begun.elapsed();
        let stalled = self.core.session().stalled().saturating_sub(stalled);
        if spent >= in_time && spent.saturating_sub(stalled) < in_time {
            self.broker.hold(Hold::Cancels, false);
            self.broker.hold(Hold::Position, false);
            self.flatten_result(request)?;
            let shown = |_: &[OrderReport], position: &PositionReport| !position.inferred;
            self.complete_snapshot("after a stall", shown)?;
            self.flatten_all()?;
            self.complete_snapshot("before another try", shown)?;
            return Ok(false);
        }
        ensure(
            !received.iter().any(is_flatten),
            "the flatten closed before its cancels were answered",
        )?;
        self.order(&sell, OrderStatus::PartiallyFilled)?;
        self.order(&buy, OrderStatus::Filled)?;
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
    fn three_waiting_entries(&mut self) -> Result<[String; 3], Failure> {
        self.broker.hold(Hold::Orders, true);
        let mut enter = || self.enter(OrderSide::Buy, -10);
        let waiting = [enter()?, enter()?, enter()?];
        self.placed(&waiting[0])?;
        Ok(waiting)
    }

    /// Flatten, and answer what waited only once the flatten reached the broker.
    fn flatten_while_held(&mut self) -> Outcome {
        let request = self.flatten()?;
        self.closes(1)?;
        self.broker.hold(Hold::Orders, false);
        self.flattened(request, true)?;
        self.net(Decimal::ZERO)
    }

    fn at_broker(&mut self, request: &BrokerRequest) -> Outcome {
        self.wait_until(&format!("the broker to receive {request:?}"), |broker| {
            broker.requests_received().contains(request)
        })
    }

    fn placed(&mut self, id: &str) -> Outcome {
        self.at_broker(&BrokerRequest::Place(Some(id.to_string())))
    }

    /// Listen a while, then check that the broker received nothing since `before`.
    fn nothing_since(&mut self, before: &[BrokerRequest], after: &str) -> Outcome {
        self.listen(self.quiet())?;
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
        self.mark()?;
        let request = self.core.watch(&self.market.symbol)?;
        self.wait_for("an exec_snapshot", |message| match message {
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
        let deadline = self.core.session().deadline();
        loop {
            let (orders, position, complete) = self.snapshot()?;
            if complete && ready(&orders, &position) {
                return Ok((orders, position));
            }
            if Instant::now() >= deadline {
                return Err(Failure::Timeout(format!("a complete snapshot {what}")));
            }
            self.listen(RETRY)?;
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

/// What only the fake core can do: messages and ids of the scenario's own choice.
impl Stage<'_, FakeCore> {
    fn send(&mut self, message: &HostToPluginMsg) -> Outcome {
        self.mark()?;
        self.core.session_mut().send(message)
    }

    fn send_line(&mut self, line: &str) -> Outcome {
        self.mark()?;
        self.core.session_mut().send_line(line)
    }

    fn send_flatten(&mut self, request: u64) -> Outcome {
        let symbol = self.market.symbol.clone();
        self.send(&HostToPluginMsg::Flatten { request, symbol })
    }

    fn entry(&self, id: &str) -> HostToPluginMsg {
        limit_order(&self.market, id, OrderRole::Entry, OrderSide::Buy, -10)
    }

    /// An order that closes a long position.
    fn close(&self, id: &str) -> HostToPluginMsg {
        limit_order(&self.market, id, OrderRole::Close, OrderSide::Sell, 10)
    }

    /// The set protecting a long position, and its ids: a stop, and a target when
    /// `pair`.
    fn set(&self, name: &str, pair: bool) -> (HostToPluginMsg, Vec<String>) {
        let stop_id = format!("{name}-stop");
        let target_id = format!("{name}-target");
        let limited = self.execution().stops == StopStyle::Limit;
        let set = ProtectPlace {
            stop_id: Some(stop_id.clone()),
            target_id: pair.then(|| target_id.clone()),
            symbol: self.market.symbol.clone(),
            side: OrderSide::Sell,
            quantity: ENTRY_SIZE,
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
        self.execution().linked_exits
    }

    fn place_entry(&mut self, id: &str) -> Outcome {
        self.send(&self.entry(id))?;
        self.order(id, OrderStatus::Working).map(drop)
    }

    fn protect(&mut self, name: &str) -> Result<Vec<String>, Failure> {
        let (set, ids) = self.set(name, self.pairs());
        self.send(&set)?;
        for id in &ids {
            self.order(id, OrderStatus::Working)?;
        }
        Ok(ids)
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

    /// Amend the limit price, the stop price, or neither, given in ticks.
    fn amend(&mut self, id: &str, price: Option<i64>, stop: Option<i64>) -> Result<u64, Failure> {
        let request = self.core.request();
        self.send(&HostToPluginMsg::OrderAmend {
            request,
            id: id.to_string(),
            price: price.map(|ticks| self.price(ticks)),
            stop_price: stop.map(|ticks| self.price(ticks)),
            stop_limit: None,
        })?;
        Ok(request)
    }
}

/// The order report on `id`, when `message` is one.
fn report_on(id: &str, message: &PluginToHostMsg) -> Option<OrderReport> {
    match message {
        PluginToHostMsg::OrderReport(report) if report.id.as_deref() == Some(id) => {
            Some(report.clone())
        }
        _ => None,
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
    stage.barrier()?;
    let before = stage.broker.requests_received();
    stage.send(&entry)?;
    stage.repeated("a", &[OrderStatus::Working])?;
    stage.nothing_since(&before, "a repeated id")?;

    stage.broker.fill("a", ENTRY_SIZE, stage.price(-1));
    stage.order("a", OrderStatus::Filled)?;
    stage.barrier()?;
    stage.send(&entry)?;
    stage.repeated("a", &[OrderStatus::Filled])?;
    stage.nothing_since(&before, "the id of a filled order")
}

fn unanswered_order_is_never_rejected(core: &mut FakeCore, broker: &mut dyn Broker) -> Outcome {
    let mut stage = Stage::open(core, broker)?;
    let entry = stage.entry("a");
    stage.broker.hold(Hold::Orders, true);
    stage.send(&entry)?;
    stage.placed("a")?;
    stage.barrier()?;
    let before = stage.broker.requests_received();
    stage.send(&entry)?;
    // The broker has it: it may be live, so no final state is true.
    stage.repeated("a", &[OrderStatus::Queued, OrderStatus::Unknown])?;
    stage.nothing_since(&before, "the repeat of an unanswered id")?;
    stage.broker.hold(Hold::Orders, false);
    stage.order("a", OrderStatus::Working).map(drop)
}

fn repeated_set_is_a_repeat_as_a_whole(core: &mut FakeCore, broker: &mut dyn Broker) -> Outcome {
    let mut stage = Stage::open(core, broker)?;
    stage.open_position()?;
    let ids = stage.protect("one")?;
    stage.barrier()?;
    let before = stage.broker.requests_received();
    let (set, _) = stage.set("one", stage.pairs());
    stage.send(&set)?;
    for id in &ids {
        stage.repeated(id, &[OrderStatus::Working])?;
    }
    stage.nothing_since(&before, "a repeated set")?;

    if !stage.pairs() {
        return Ok(());
    }
    for (new_id, repeated) in [("new-target", &ids[0]), ("new-stop", &ids[1])] {
        stage.send(&stage.partly_repeated("one", new_id))?;
        stage.repeated(repeated, &[OrderStatus::Working])?;
        stage.refused(new_id)?;
    }
    stage.nothing_since(&before, "a set that repeats one id")
}

fn second_set_waits_for_a_live_one(core: &mut FakeCore, broker: &mut dyn Broker) -> Outcome {
    let mut stage = Stage::open(core, broker)?;
    stage.open_position()?;
    let first = stage.protect("one")?;
    stage.barrier()?;
    let before = stage.broker.requests_received();
    let (set, ids) = stage.set("two", stage.pairs());
    stage.send(&set)?;
    for id in &ids {
        stage.refused(id)?;
    }
    stage.nothing_since(&before, "a second set")?;
    for id in &first {
        // A venue may cancel the second of a linked pair itself.
        stage.cancel(id)?;
        stage.order(id, OrderStatus::Cancelled)?;
    }

    stage.broker.hold(Hold::Orders, true);
    let (set, ids) = stage.set("three", stage.pairs());
    stage.send(&set)?;
    for id in &ids {
        stage.placed(id)?;
    }
    stage.broker.link(false);
    stage.link(false)?;
    stage.broker.link(true);
    stage.link(true)?;
    let (set, ids) = stage.set("four", stage.pairs());
    stage.send(&set)?;
    stage.placed(&ids[0])
}

fn cancel_passes_waiting_entries(core: &mut dyn Driver, broker: &mut dyn Broker) -> Outcome {
    let mut stage = Stage::open(core, broker)?;
    let resting = stage.resting(OrderSide::Buy, -10)?;
    let [first, second, third] = stage.three_waiting_entries()?;
    let request = stage.cancel(&resting)?;
    stage.at_broker(&BrokerRequest::Cancel(Some(resting.clone())))?;
    stage.result(request, true)?;
    stage.order(&resting, OrderStatus::Cancelled)?;

    stage.barrier()?;
    stage.listen(stage.quiet())?;
    let sent = BrokerRequest::Place(Some(third.clone()));
    if stage.broker.requests_received().contains(&sent) {
        // This plugin queues nothing, and its venue may cancel only what it answered.
        stage.broker.hold(Hold::Orders, false);
        stage.order(&third, OrderStatus::Working)?;
        let request = stage.cancel(&third)?;
        stage.result(request, true)?;
        return stage.dropped(&third);
    }
    let request = stage.cancel(&third)?;
    stage.result(request, true)?;
    stage.dropped(&third)?;
    let before = stage.broker.requests_received().len();
    stage.broker.hold(Hold::Orders, false);
    for id in [&first, &second] {
        stage.order(id, OrderStatus::Working)?;
    }
    stage.listen(stage.quiet())?;
    let later = stage.broker.requests_received().split_off(before);
    ensure(
        !later.contains(&sent),
        "a cancelled order reached the broker later",
    )
}

fn flatten_passes_waiting_entries(core: &mut dyn Driver, broker: &mut dyn Broker) -> Outcome {
    let mut stage = Stage::open(core, broker)?;
    stage.open_position()?;
    let waiting = stage.three_waiting_entries()?;
    stage.flatten_while_held()?;
    stage.listen(stage.quiet())?;
    let received = stage.broker.requests_received();
    let later = received
        .iter()
        .skip_while(|request| !is_flatten(request) && !matches!(request, BrokerRequest::Cancel(_)))
        .any(|request| matches!(request, BrokerRequest::Place(_)) && !is_flatten(request));
    ensure(
        !later,
        "a queued order reached the broker after the flatten",
    )?;
    for id in &waiting {
        // One the broker had not answered may outlive the 2 s for its cancel.
        if !received.contains(&BrokerRequest::Place(Some(id.clone()))) {
            stage.dropped(id)?;
        }
    }
    Ok(())
}

fn closes_are_never_queued(core: &mut FakeCore, broker: &mut dyn Broker) -> Outcome {
    let mut stage = Stage::open(core, broker)?;
    stage.open_position()?;
    let waiting = stage.three_waiting_entries()?;
    stage.send(&stage.close("c"))?;
    stage.placed("c")?;
    stage.broker.hold(Hold::Orders, false);
    for id in waiting.iter().map(String::as_str).chain(["c"]) {
        stage.order(id, OrderStatus::Working)?;
    }

    stage.broker.link(false);
    stage.link(false)?;
    let before = stage.broker.requests_received();
    stage.send(&stage.close("d"))?;
    stage.refused("d")?;
    let request = stage.flatten()?;
    stage.flattened(request, false)?;
    stage.broker.link(true);
    stage.link(true)?;
    stage.nothing_since(&before, "an exit refused without a link")
}

fn blocked_entries_keep_exits(core: &mut FakeCore, broker: &mut dyn Broker) -> Outcome {
    let mut stage = Stage::open(core, broker)?;
    stage.open_position()?;
    stage.place_entry("b")?;
    stage.broker.block_entries();
    stage.wait_for("entries: blocked", |message| match message {
        PluginToHostMsg::ExecStatus {
            entries: EntryGate::Blocked,
            ..
        } => Some(()),
        _ => None,
    })?;
    let before = stage.broker.requests_received();
    stage.send(&stage.entry("c"))?;
    stage.refused("c")?;
    stage.send(&stage.entry("b"))?;
    stage.repeated("b", &[OrderStatus::Working])?;
    stage.nothing_since(&before, "a blocked entry or a repeat")?;

    let request = stage.amend("b", Some(-11), None)?;
    stage.result(request, true)?;
    stage.at_broker(&BrokerRequest::Amend(Some("b".to_string())))?;
    stage.protect("one")?;
    stage.send(&stage.close("d"))?;
    stage.order("d", OrderStatus::Working)?;
    let request = stage.cancel("b")?;
    stage.result(request, true)?;
    stage.order("b", OrderStatus::Cancelled)?;
    stage.flatten_all().map(drop)
}

fn end_of_file_sends_nothing(core: &mut dyn Driver, broker: &mut dyn Broker) -> Outcome {
    leaves_the_broker_alone(core, broker, Goodbye::EndOfFile)
}

fn shutdown_sends_nothing(core: &mut dyn Driver, broker: &mut dyn Broker) -> Outcome {
    leaves_the_broker_alone(core, broker, Goodbye::Shutdown)
}

/// Leave with a position, a resting order and unanswered entries.
fn leaves_the_broker_alone(
    core: &mut dyn Driver,
    broker: &mut dyn Broker,
    goodbye: Goodbye,
) -> Outcome {
    let mut stage = Stage::open(core, broker)?;
    stage.open_position()?;
    stage.resting(OrderSide::Buy, -10)?;
    stage.three_waiting_entries()?;
    // What the plugin sent before it was told to leave may still be on its way.
    stage.barrier()?;
    stage.listen(stage.quiet())?;
    let before = stage.broker.requests_received();
    stage.core.end(goodbye)?;
    stage.broker.hold(Hold::Orders, false);
    thread::sleep(stage.quiet());
    stage.unchanged(&before, "something after the core left")
}

fn restart_keeps_ids(core: &mut FakeCore, broker: &mut dyn Broker) -> Outcome {
    let mut stage = Stage::open(core, broker)?;
    let first = stage.open_position()?;
    let ids = stage.protect("one")?;
    stage.place_entry("b")?;
    stage.broker.fill("b", Decimal::ONE, stage.price(-10));
    stage.order("b", OrderStatus::PartiallyFilled)?;
    let before = stage.broker.requests_received();

    stage.restart()?;
    let mut expected = vec![
        (first.as_str(), OrderStatus::Filled),
        ("b", OrderStatus::PartiallyFilled),
    ];
    expected.extend(ids.iter().map(|id| (id.as_str(), OrderStatus::Working)));
    stage.snapshot_names(&expected)?;
    stage.send(&stage.entry("b"))?;
    stage.nothing_since(&before, "an id repeated after a restart")?;
    stage.repeated("b", &[OrderStatus::PartiallyFilled])?;
    if stage.pairs() {
        stage.send(&stage.partly_repeated("one", "new-target"))?;
        let new = stage.answer("new-target")?.status;
        ensure(
            new == OrderStatus::Unknown,
            format!("after a restart 'new-target' must be unknown, and is {new:?}"),
        )?;
        stage.nothing_since(&before, "a set partly repeated after a restart")?;
    }
    let request = stage.cancel("b")?;
    stage.at_broker(&BrokerRequest::Cancel(Some("b".to_string())))?;
    stage.result(request, true)?;
    stage.barrier()?;
    let before = stage.broker.requests_received();
    stage.core.end(Goodbye::Shutdown)?;
    thread::sleep(stage.quiet());
    stage.unchanged(&before, "something for the protective set at shutdown")
}

fn snapshot_lists_final_orders(core: &mut FakeCore, broker: &mut dyn Broker) -> Outcome {
    let mut stage = Stage::open(core, broker)?;
    let first = stage.open_position()?;
    stage.place_entry("b")?;
    let request = stage.cancel("b")?;
    stage.result(request, true)?;
    stage.place_entry("c")?;
    stage.protect("one")?;
    let (second, refused) = stage.set("two", stage.pairs());
    stage.send(&second)?;
    stage.refused(&refused[0])?;
    stage.snapshot_names(&[
        (first.as_str(), OrderStatus::Filled),
        ("b", OrderStatus::Cancelled),
        ("c", OrderStatus::Working),
        ("one-stop", OrderStatus::Working),
        ("two-stop", OrderStatus::Rejected),
    ])?;
    stage.send(&stage.close("d"))?;
    stage.order("d", OrderStatus::Working)?;
    stage.sold_while_position_lags("d")?;
    let request = stage.flatten()?;
    stage.flattened(request, false).map(drop)
}

fn foreign_order_is_left_alone(core: &mut dyn Driver, broker: &mut dyn Broker) -> Outcome {
    let mut stage = Stage::open(core, broker)?;
    // Before the foreign order: a core may refuse entries while there is one.
    stage.open_position()?;
    let resting = stage.resting(OrderSide::Buy, -10)?;
    stage.broker.place_foreign();
    let listed = |orders: &[OrderReport]| orders.iter().any(is_foreign);
    stage.complete_snapshot("with the foreign order", |orders, _| listed(orders))?;
    stage.foreign_untouched()?;
    let left = stage.flatten_all()?;
    stage.order(&resting, OrderStatus::Cancelled)?;
    let (orders, _) = stage.complete_snapshot("after the flatten", |_, _| true)?;
    if stage.execution().flatten_cancels == FlattenCancels::All {
        return ensure(!listed(&orders), "the flatten left a foreign order");
    }
    ensure(listed(&orders), "the flatten reached a foreign order")?;
    ensure(listed(&left), "the flatten did not name the foreign order")?;
    stage.foreign_untouched()
}

fn flatten_runs_once_per_request(core: &mut FakeCore, broker: &mut dyn Broker) -> Outcome {
    let mut stage = Stage::open(core, broker)?;
    stage.open_position()?;
    // The second arrives while the first may still be running.
    let request = stage.flatten()?;
    stage.send_flatten(request)?;
    stage.flattened(request, true)?;
    stage.barrier()?;
    stage.listen(stage.quiet())?;
    stage.closes(1)?;
    stage.net(Decimal::ZERO)?;
    stage.open_position()?;
    let before = stage.broker.requests_received();
    stage.send_flatten(request)?;
    stage.wait_for("the repeated flatten_result", |message| match message {
        PluginToHostMsg::FlattenResult { request: again, .. } if *again == request => Some(()),
        _ => None,
    })?;
    stage.nothing_since(&before, "a repeated flatten request")?;
    stage.flatten_all().map(drop)
}

fn flatten_is_per_symbol(core: &mut dyn Driver, broker: &mut dyn Broker) -> Outcome {
    let mut stage = Stage::open(core, broker)?;
    let first = stage.market.symbol.clone();
    stage.open_position()?;
    stage.resting(OrderSide::Buy, -10)?;
    stage.broker.hold(Hold::Cancels, true);
    let running = stage.flatten()?;

    stage.market.symbol = stage.market.other.clone();
    stage.complete_snapshot("of the other symbol", |_, _| true)?;
    stage.open_position()?;
    stage.flatten_all()?;
    stage.broker.hold(Hold::Cancels, false);
    stage.flattened(running, true)?;
    stage.position(&first, Decimal::ZERO)
}

fn flatten_closes_what_is_open_after_its_cancels(
    core: &mut dyn Driver,
    broker: &mut dyn Broker,
) -> Outcome {
    try_closing_after_cancels(core, broker, |stage, _| {
        Ok((stage.resting(OrderSide::Sell, 10)?, 10))
    })
}

fn flatten_counts_the_fills_of_a_stop(core: &mut FakeCore, broker: &mut dyn Broker) -> Outcome {
    try_closing_after_cancels(core, broker, |stage, attempt| {
        Ok((stage.protect(&format!("one{attempt}"))?.remove(0), -50))
    })
}

fn flatten_names_a_stop_still_live(core: &mut FakeCore, broker: &mut dyn Broker) -> Outcome {
    let mut stage = Stage::open(core, broker)?;
    stage.open_position()?;
    let stop = stage.protect("one")?.remove(0);
    stage.broker.hold(Hold::Cancels, true);
    let request = stage.flatten()?;
    if stage.venue_flattens(0)? {
        return Ok(());
    }
    let left = stage.flattened(request, true)?;
    ensure(
        left.iter().any(|order| order.id.as_ref() == Some(&stop)),
        "the flatten did not name the stop whose cancel is unanswered",
    )?;
    stage.net(Decimal::ZERO)
}

/// `sell` rests an order against the position and names the ticks it fills at.
fn try_closing_after_cancels<D: Driver + ?Sized>(
    core: &mut D,
    broker: &mut dyn Broker,
    sell: impl Fn(&mut Stage<'_, D>, usize) -> Result<(String, i64), Failure>,
) -> Outcome {
    let mut stage = Stage::open(core, broker)?;
    for attempt in 1..=ATTEMPTS {
        if stage.closes_after_its_cancels(attempt, &sell)? {
            return Ok(());
        }
    }
    Err(Failure::TooSlow)
}

fn flatten_waits_two_seconds_for_its_cancels(
    core: &mut dyn Driver,
    broker: &mut dyn Broker,
) -> Outcome {
    let mut stage = Stage::open(core, broker)?;
    let wait = stage.core.session().limits().cancel;
    stage.open_position()?;
    let resting = stage.resting(OrderSide::Buy, -10)?;
    stage.broker.hold(Hold::Cancels, true);
    let begun = Instant::now();
    let mut pressed = vec![stage.flatten()?];
    if stage.venue_flattens(0)? {
        return Ok(());
    }
    // Pressed again until one closes. A wait that began again with each press would
    // never end, so a healthy plugin has `wait` twice over to spare. A press
    // the plugin handled before `wait` had passed replaced every one before it; on
    // a machine too slow for that, a plugin that replaces nothing is not caught.
    // Nor is, on any machine, a close less than one pause too early.
    let mut handled = 0;
    loop {
        stage.listen(wait.mul_f64(0.3))?;
        if stage.broker.requests_received().iter().any(is_flatten) {
            break;
        }
        if begun.elapsed() >= wait * 3 {
            stage.closes(1)?;
            return ensure(
                false,
                "the flatten began its wait again when it replaced another",
            );
        }
        pressed.push(stage.halt()?);
        stage.barrier()?;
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
        left.iter().any(|order| order.id.as_ref() == Some(&resting)),
        "the flatten did not name the order whose cancel is unanswered",
    )?;
    stage.listen(stage.quiet())?;
    stage.closes(1)?;
    stage.net(Decimal::ZERO)
}

fn flatten_cancels_a_resting_close(core: &mut dyn Driver, broker: &mut dyn Broker) -> Outcome {
    let mut stage = Stage::open(core, broker)?;
    stage.open_position()?;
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
    let request = stage.halt()?;
    // The rest may be in the same order or, when the close was split, in another.
    stage.wait_until(
        "the broker to receive Cancel of the resting close",
        |broker| {
            let received = broker.requests_received();
            received.iter().any(|request| match request {
                BrokerRequest::Cancel(Some(other)) => other.starts_with(&id),
                _ => false,
            })
        },
    )?;
    stage.flattened(request, true)?;
    stage.net(Decimal::ZERO)
}

fn flatten_order_keeps_its_id(core: &mut dyn Driver, broker: &mut dyn Broker) -> Outcome {
    let mut stage = Stage::open(core, broker)?;
    stage.open_position()?;
    let request = stage.flatten()?;
    let id = flatten_id(request);
    let report = stage.order(&id, OrderStatus::Filled)?;
    ensure(
        !report.own && report.role == Some(OrderRole::Close),
        format!("'{id}' must be own: false and role close: {report:?}"),
    )?;
    stage.flattened(request, true)?;
    stage.restart()?;
    stage.snapshot_names(&[(id.as_str(), OrderStatus::Filled)])
}

fn unanswered_close_is_unknown(core: &mut dyn Driver, broker: &mut dyn Broker) -> Outcome {
    let mut stage = Stage::open(core, broker)?;
    stage.open_position()?;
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
    stage.order(&id, OrderStatus::Unknown)?;
    stage.broker.hold(Hold::Orders, false);
    stage.order(&id, OrderStatus::Filled)?;
    stage.net(Decimal::ZERO)
}

fn lagging_position_is_said(core: &mut dyn Driver, broker: &mut dyn Broker) -> Outcome {
    let mut stage = Stage::open(core, broker)?;
    stage.open_position()?;
    let sale = stage.resting(OrderSide::Sell, 10)?;
    stage.sold_while_position_lags(&sale)?;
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
    let two_prices = stage.execution().stops == StopStyle::Limit;
    let (request, old, moved, kept) = if two_prices {
        let mut entry = stage.entry("a");
        if let HostToPluginMsg::OrderPlace(order) = &mut entry {
            order.kind = OrderKind::Stop;
            order.price = None;
            order.stop_price = Some(stage.price(100));
            order.stop_limit = Some(stage.price(110));
        }
        stage.send(&entry)?;
        stage.order("a", OrderStatus::Working)?;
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
    let report = stage.wait_for("a report with the new price", |message| match message {
        PluginToHostMsg::OrderReport(report)
            if report.id.as_deref() == Some("a") && (report.stop_price, report.price) != old =>
        {
            Some(report.clone())
        }
        _ => None,
    })?;
    ensure(
        (report.stop_price, report.price, report.quantity) == (moved, kept, ENTRY_SIZE),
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
    stage.open_position()?;
    if stage.pairs() {
        let ids = stage.protect("one")?;
        stage.broker.fill(&ids[1], ENTRY_SIZE, stage.price(40));
        stage.order(&ids[1], OrderStatus::Filled)?;
        stage.order(&ids[0], OrderStatus::Cancelled)?;
        return stage.net(Decimal::ZERO);
    }
    let before = stage.broker.requests_received();
    let (pair, ids) = stage.set("one", true);
    stage.send(&pair)?;
    for id in &ids {
        stage.refused(id)?;
    }
    stage.nothing_since(&before, "a pair the plugin cannot link")
}

fn lost_link_is_said(core: &mut FakeCore, broker: &mut dyn Broker) -> Outcome {
    let mut stage = Stage::open(core, broker)?;
    stage.broker.hold(Hold::Orders, true);
    stage.send(&stage.entry("a"))?;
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
    stage.send(&stage.entry("a"))?;
    stage.repeated("a", &[OrderStatus::Unknown])
}

fn refused_line_is_answered(core: &mut FakeCore, broker: &mut dyn Broker) -> Outcome {
    let mut stage = Stage::open(core, broker)?;
    stage.place_entry("a")?;
    let before = stage.broker.requests_received();
    let (amend, flatten) = (stage.core.request(), stage.core.request());
    let symbol = stage.market.symbol.clone();
    // A price and a quantity as JSON numbers, and a line that names nothing.
    stage.send_line(&format!(
        r#"{{"type":"order_amend","request":{amend},"id":"a","price":5}}"#
    ))?;
    stage.result(amend, false)?;
    stage.send_line(&format!(
        r#"{{"type":"flatten","request":{flatten},"symbol":5}}"#
    ))?;
    stage.flattened(flatten, false)?;
    stage.send_line(&format!(
        r#"{{"type":"order_place","id":"b","symbol":"{symbol}","side":"buy","kind":"market","role":"entry","quantity":2}}"#
    ))?;
    stage.refused("b")?;
    stage.send_line("{}")?;
    stage.nothing_since(&before, "a refused line")?;
    stage.place_entry("c")
}
