//! A session under test and the moves the scenarios share.

use std::collections::BTreeSet;
use std::time::{Duration, Instant};

use quantick_plugin_protocol::{
    Decimal, FLATTEN_ID_PREFIX, HostToPluginMsg, OrderReport, OrderRole, OrderSide, OrderStatus,
    PluginExecution, PluginToHostMsg, PositionReport, ProtectPlace, RefusalReason, StopStyle,
};

use super::{AccountChange, Broker, BrokerRequest, Hold};
use crate::driver::{Driver, ENTRY_SIZE, Market};
use crate::fake_core::{FakeCore, limit_order};
use crate::session::{Failure, TICK, account_in, now_ms};

/// The pause before an incomplete snapshot is asked for again.
const RETRY: Duration = Duration::from_millis(50);
/// What a busy machine may add to a limit of the protocol.
const GRACE: Duration = Duration::from_secs(2);

pub(super) type Outcome = Result<(), Failure>;

pub(super) fn ensure(kept: bool, broken: impl Into<String>) -> Outcome {
    if kept {
        return Ok(());
    }
    Err(Failure::Broken(broken.into()))
}

/// `sent`, `orders` and `reason` of a `flatten_result`.
type FlattenAnswer = (bool, Vec<OrderReport>, Option<RefusalReason>);

/// A session watching the broker's symbol, and the moves scenarios share.
pub(super) struct Stage<'a, D: Driver + ?Sized> {
    pub(super) core: &'a mut D,
    pub(super) broker: &'a mut dyn Broker,
    pub(super) market: Market,
    /// The first message that arrived after the last send.
    mark: usize,
}

/// What every driver can do.
impl<'a, D: Driver + ?Sized> Stage<'a, D> {
    pub(super) fn open(core: &'a mut D, broker: &'a mut dyn Broker) -> Result<Self, Failure> {
        let market = broker.market();
        let mut stage = Self {
            core,
            broker,
            market,
            mark: 0,
        };
        stage.link(true)?;
        stage.account_named()?;
        stage.known_position("at the start")?;
        Ok(stage)
    }

    /// Every message that sends names the account, so nothing goes before it.
    fn account_named(&mut self) -> Outcome {
        self.wait_for("an exec_account", |message| account_in(message).map(drop))
    }

    /// Wait for a snapshot with a `net`: a core sends no entry before it knows one.
    pub(super) fn known_position(&mut self, when: &str) -> Outcome {
        let what = format!("with a net {when}");
        self.complete_snapshot(&what, |_, position| position.net.is_some())
            .map(drop)
    }

    pub(super) fn restart(&mut self) -> Outcome {
        self.core.restart()?;
        self.mark = 0;
        self.link(true)?;
        self.account_named()?;
        self.complete_snapshot("after the restart", |_, _| true)
            .map(drop)
    }

    pub(super) fn quiet(&self) -> Duration {
        self.core.session().quiet()
    }

    pub(super) fn execution(&self) -> &PluginExecution {
        self.core.session().execution()
    }

    pub(super) fn price(&self, ticks: i64) -> Decimal {
        self.market.price(ticks)
    }

    /// Before each send: later waits look at what arrives from here on.
    pub(super) fn mark(&mut self) -> Outcome {
        while self.core.session_mut().pump(Duration::ZERO)? {}
        self.core.pump(now_ms())?;
        self.mark = self.core.session().messages().len();
        Ok(())
    }

    pub(super) fn tick(&mut self, deadline: Instant, what: &str) -> Outcome {
        if Instant::now() >= deadline {
            return Err(Failure::Timeout(what.to_string()));
        }
        self.core.session_mut().pump(TICK)?;
        self.core.pump(now_ms())
    }

    /// Wait for a message since the last send that `pick` accepts.
    pub(super) fn wait_for<T>(
        &mut self,
        what: &str,
        pick: impl FnMut(&PluginToHostMsg) -> Option<T>,
    ) -> Result<T, Failure> {
        let deadline = self.core.session().deadline();
        self.wait_from(self.mark, deadline, what, pick)
    }

    /// Wait for a message `pick` accepts, from number `next` of the session on.
    pub(super) fn wait_from<T>(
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
    pub(super) fn wait_until(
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
    pub(super) fn newest<T>(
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
    pub(super) fn order(&mut self, id: &str, status: OrderStatus) -> Result<OrderReport, Failure> {
        self.newest(
            &format!("order '{id}' to be reported {status:?}"),
            |message| report_on(id, message),
            |report| report.status == status,
        )
    }

    /// Wait until the newest position on `symbol` is `net`.
    pub(super) fn position(&mut self, symbol: &str, net: Decimal) -> Outcome {
        let pick = |message: &PluginToHostMsg| match message {
            PluginToHostMsg::PositionReport(position) if position.symbol == symbol => {
                Some(position.net)
            }
            _ => None,
        };
        self.newest(&format!("a position of {net}"), pick, |now| {
            *now == Some(net)
        })
        .map(drop)
    }

    /// Wait until the newest position on the symbol of the stage is `net`.
    pub(super) fn net(&mut self, net: Decimal) -> Outcome {
        let symbol = self.market.symbol.clone();
        self.position(&symbol, net)
    }

    /// Wait until the plugin has handled everything sent so far.
    pub(super) fn barrier(&mut self) -> Outcome {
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
    pub(super) fn listen(&mut self, time: Duration) -> Outcome {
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

    pub(super) fn link(&mut self, up: bool) -> Outcome {
        self.wait_for(&format!("exec_link up: {up}"), |message| match message {
            PluginToHostMsg::ExecLink { up: now, .. } if *now == up => Some(()),
            _ => None,
        })
    }

    pub(super) fn enter(&mut self, side: OrderSide, ticks: i64) -> Result<String, Failure> {
        self.mark()?;
        self.core.enter(side, ticks)
    }

    /// Enter, and see the order working.
    pub(super) fn resting(&mut self, side: OrderSide, ticks: i64) -> Result<String, Failure> {
        let id = self.enter(side, ticks)?;
        self.order(&id, OrderStatus::Working)?;
        Ok(id)
    }

    /// Enter and fill, for a long position of [`ENTRY_SIZE`].
    pub(super) fn open_position(&mut self) -> Result<String, Failure> {
        let id = self.resting(OrderSide::Buy, -10)?;
        self.broker.fill(&id, ENTRY_SIZE, self.price(-10));
        self.order(&id, OrderStatus::Filled)?;
        self.net(ENTRY_SIZE)?;
        Ok(id)
    }

    /// The same for a short position.
    pub(super) fn open_short(&mut self) -> Outcome {
        let id = self.resting(OrderSide::Sell, 10)?;
        self.broker.fill(&id, ENTRY_SIZE, self.price(10));
        self.order(&id, OrderStatus::Filled)?;
        self.net(-ENTRY_SIZE)
    }

    /// Check that the position is flat once every order is final.
    pub(super) fn flat_after_the_flatten(&mut self) -> Outcome {
        self.left_after_the_flatten(Decimal::ZERO)
    }

    /// Check what is open once every order is final.
    pub(super) fn left_after_the_flatten(&mut self, net: Decimal) -> Outcome {
        let (_, position) = self.complete_snapshot("after the flatten", |orders, _| {
            orders.iter().all(|order| order.status.is_final())
        })?;
        let left = position
            .net
            .map_or("unknown".to_string(), |n| n.to_string());
        ensure(
            position.net == Some(net),
            format!("the flatten left a position of {left}"),
        )
    }

    /// Sell the whole position by the resting order `id` while the broker's own
    /// number lags.
    pub(super) fn sold_while_position_lags(&mut self, id: &str) -> Outcome {
        self.broker.hold(Hold::Position, true);
        self.broker.fill(id, ENTRY_SIZE, self.price(10));
        self.order(id, OrderStatus::Filled)?;
        let (_, position, _) = self.snapshot()?;
        ensure(
            position.net.is_some(),
            "a position that only lacks a reported fill has no net",
        )?;
        ensure(
            position.net.is_some_and(|net| net.is_zero()) || position.inferred,
            "a position without a reported fill is not inferred",
        )
    }

    /// The first report on `id` since the last send.
    pub(super) fn answer(&mut self, id: &str) -> Result<OrderReport, Failure> {
        self.wait_for(&format!("a new report on '{id}'"), |message| {
            report_on(id, message)
        })
    }

    /// An order cancelled before anything of it traded.
    pub(super) fn dropped(&mut self, id: &str) -> Outcome {
        let report = self.order(id, OrderStatus::Cancelled)?;
        ensure(
            report.filled.is_zero(),
            format!("'{id}' was dropped with {} filled", report.filled),
        )
    }

    fn request_result(&mut self, request: u64) -> Result<(bool, Option<RefusalReason>), Failure> {
        self.wait_for(
            &format!("the result of request {request}"),
            |message| match message {
                PluginToHostMsg::RequestResult {
                    request: answered,
                    ok,
                    reason,
                    ..
                } if *answered == request => Some((*ok, *reason)),
                _ => None,
            },
        )
    }

    pub(super) fn result(&mut self, request: u64, expected: bool) -> Outcome {
        let (ok, _) = self.request_result(request)?;
        ensure(
            ok == expected,
            format!("request {request} was answered ok: {ok}"),
        )
    }

    pub(super) fn cancel(&mut self, id: &str) -> Result<u64, Failure> {
        self.mark()?;
        self.core.cancel(id)
    }

    pub(super) fn flatten(&mut self) -> Result<u64, Failure> {
        self.mark()?;
        self.core.flatten()
    }

    pub(super) fn halt(&mut self) -> Result<u64, Failure> {
        self.mark()?;
        self.core.halt()
    }

    /// The answer to a flatten, in time, and the orders it says are left.
    pub(super) fn flattened(
        &mut self,
        request: u64,
        expected: bool,
    ) -> Result<Vec<OrderReport>, Failure> {
        let (sent, orders) = self.flatten_result(request)?;
        ensure(
            sent == expected,
            format!("flatten {request} was answered sent: {sent}"),
        )?;
        Ok(orders)
    }

    pub(super) fn flatten_result(
        &mut self,
        request: u64,
    ) -> Result<(bool, Vec<OrderReport>), Failure> {
        let (sent, orders, _) = self.flatten_answer(request)?;
        Ok((sent, orders))
    }

    fn flatten_answer(&mut self, request: u64) -> Result<FlattenAnswer, Failure> {
        let session = self.core.session();
        let deadline = Instant::now() + session.limits().flatten + GRACE;
        let deadline = deadline.min(session.deadline());
        // The whole session: the answer may be older than the last send.
        self.wait_from(0, deadline, "a flatten_result", |message| match message {
            PluginToHostMsg::FlattenResult {
                request: answered,
                sent,
                orders,
                reason,
                ..
            } if *answered == request => Some((*sent, orders.clone(), *reason)),
            _ => None,
        })
    }

    /// Change the account at the broker and wait until the plugin says so. The driver is
    /// not told to look, so what it sends next still names the old account. Until then
    /// the plugin must have reported each of `open` as unknown.
    pub(super) fn change_account_unseen(&mut self, what: AccountChange, open: &[&str]) -> Outcome {
        self.mark()?;
        let said = self.core.session().messages().iter();
        let old = said.rev().find_map(account_in);
        self.broker.change_account(what);
        let deadline = self.core.session().deadline();
        let new =
            |message: &PluginToHostMsg| account_in(message).is_some_and(|now| Some(now) != old);
        loop {
            let since = || self.core.session().messages().iter().skip(self.mark);
            if since().any(new) {
                let mut newest = open.iter().map(|id| {
                    let before = since().take_while(|message| !new(message));
                    (
                        id,
                        before.filter_map(|message| report_on(id, message)).last(),
                    )
                });
                let known = newest.find(|(_, report)| {
                    report.as_ref().map(|report| report.status) != Some(OrderStatus::Unknown)
                });
                return ensure(
                    known.is_none(),
                    format!("an open order must be unknown before the new account: {known:?}"),
                );
            }
            if Instant::now() >= deadline {
                return Err(Failure::Timeout("the new exec_account".to_string()));
            }
            self.core.session_mut().pump(TICK)?;
        }
    }

    /// The first report on `id` since the account changed refuses it for that.
    pub(super) fn order_refused_for_account(&mut self, id: &str) -> Outcome {
        let report = self.answer(id)?;
        ensure(
            report.status == OrderStatus::Rejected
                && report.reason == Some(RefusalReason::AccountMismatch),
            format!(
                "'{id}' must be rejected for its account, and is {:?} for {:?}",
                report.status, report.reason
            ),
        )
    }

    pub(super) fn request_refused_for_account(&mut self, request: u64) -> Outcome {
        let answer = self.request_result(request)?;
        ensure(
            answer == (false, Some(RefusalReason::AccountMismatch)),
            format!("request {request} must be refused for its account, and says {answer:?}"),
        )
    }

    /// The orders a flatten names that stopped for its account.
    pub(super) fn flatten_stopped_for_account(
        &mut self,
        request: u64,
    ) -> Result<Vec<OrderReport>, Failure> {
        let (sent, orders, reason) = self.flatten_answer(request)?;
        ensure(
            !sent && reason == Some(RefusalReason::AccountMismatch),
            format!("the flatten did not stop for its account: sent: {sent}, {reason:?}"),
        )?;
        Ok(orders)
    }

    /// Flatten, and see it answered and the position flat.
    pub(super) fn flatten_all(&mut self) -> Result<Vec<OrderReport>, Failure> {
        let request = self.flatten()?;
        let orders = self.flattened(request, true)?;
        self.net(Decimal::ZERO)?;
        Ok(orders)
    }

    /// Wait until the broker received `count` flattens, and never see more. The
    /// closing orders of one request are one flatten.
    pub(super) fn closes(&mut self, count: usize) -> Outcome {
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
    pub(super) fn venue_flattens(&mut self, before: usize) -> Result<bool, Failure> {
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
    pub(super) fn closes_after_its_cancels(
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
        self.flat_after_the_flatten()?;
        Ok(true)
    }

    /// Three entries, the first of which the broker received and leaves unanswered.
    pub(super) fn three_waiting_entries(&mut self) -> Result<[String; 3], Failure> {
        self.broker.hold(Hold::Orders, true);
        let mut enter = || self.enter(OrderSide::Buy, -10);
        let waiting = [enter()?, enter()?, enter()?];
        self.placed(&waiting[0])?;
        Ok(waiting)
    }

    /// Flatten, and answer what waited only once the flatten reached the broker.
    pub(super) fn flatten_while_held(&mut self) -> Outcome {
        let request = self.flatten()?;
        self.closes(1)?;
        self.broker.hold(Hold::Orders, false);
        self.flattened(request, true)?;
        self.net(Decimal::ZERO)
    }

    pub(super) fn at_broker(&mut self, request: &BrokerRequest) -> Outcome {
        self.wait_until(&format!("the broker to receive {request:?}"), |broker| {
            broker.requests_received().contains(request)
        })
    }

    pub(super) fn placed(&mut self, id: &str) -> Outcome {
        self.at_broker(&BrokerRequest::Place(Some(id.to_string())))
    }

    /// Listen a while, then check that the broker received nothing since `before`.
    pub(super) fn nothing_since(&mut self, before: &[BrokerRequest], after: &str) -> Outcome {
        self.listen(self.quiet())?;
        self.unchanged(before, after)
    }

    pub(super) fn unchanged(&mut self, before: &[BrokerRequest], after: &str) -> Outcome {
        let now = self.broker.requests_received();
        ensure(
            now == before,
            format!("{after} reached the broker: {before:?} became {now:?}"),
        )
    }

    pub(super) fn foreign_untouched(&mut self) -> Outcome {
        let touched = self.broker.requests_received().iter().any(|request| {
            matches!(
                request,
                BrokerRequest::Amend(None) | BrokerRequest::Cancel(None)
            )
        });
        ensure(!touched, "the plugin touched a foreign order")
    }

    pub(super) fn snapshot(&mut self) -> Result<(Vec<OrderReport>, PositionReport, bool), Failure> {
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
    pub(super) fn complete_snapshot(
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

    pub(super) fn position_is_unknown(&mut self) -> Outcome {
        let (_, position) = self.complete_snapshot("without a position", |_, _| true)?;
        ensure(
            position.net.is_none(),
            format!(
                "an unknown position has no net, and says {:?}",
                position.net
            ),
        )
    }

    /// Check a complete snapshot against `(id, status)` rows.
    pub(super) fn snapshot_names(&mut self, expected: &[(&str, OrderStatus)]) -> Outcome {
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
    pub(super) fn send(&mut self, message: &HostToPluginMsg) -> Outcome {
        self.mark()?;
        self.core.session_mut().send(message)
    }

    pub(super) fn send_line(&mut self, line: &str) -> Outcome {
        self.mark()?;
        self.core.session_mut().send_line(line)
    }

    pub(super) fn send_flatten(&mut self, request: u64) -> Outcome {
        self.send(&HostToPluginMsg::Flatten {
            account: self.core.account().clone(),
            request,
            symbol: self.market.symbol.clone(),
        })
    }

    pub(super) fn entry(&self, id: &str) -> HostToPluginMsg {
        limit_order(
            &self.market,
            self.core.account(),
            id,
            OrderRole::Entry,
            OrderSide::Buy,
            -10,
        )
    }

    /// An order that closes a long position.
    pub(super) fn close(&self, id: &str) -> HostToPluginMsg {
        limit_order(
            &self.market,
            self.core.account(),
            id,
            OrderRole::Close,
            OrderSide::Sell,
            10,
        )
    }

    /// The set protecting a long position, and its ids: a stop, and a target when
    /// `pair`.
    pub(super) fn set(&self, name: &str, pair: bool) -> (HostToPluginMsg, Vec<String>) {
        let stop_id = format!("{name}-stop");
        let target_id = format!("{name}-target");
        let limited = self.execution().stops == StopStyle::Limit;
        let set = ProtectPlace {
            account: self.core.account().clone(),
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
    pub(super) fn partly_repeated(&self, name: &str, new_id: &str) -> HostToPluginMsg {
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
    pub(super) fn pairs(&self) -> bool {
        self.execution().linked_exits
    }

    pub(super) fn place_entry(&mut self, id: &str) -> Outcome {
        self.send(&self.entry(id))?;
        self.order(id, OrderStatus::Working).map(drop)
    }

    pub(super) fn protect(&mut self, name: &str) -> Result<Vec<String>, Failure> {
        let (set, ids) = self.set(name, self.pairs());
        self.send(&set)?;
        for id in &ids {
            self.order(id, OrderStatus::Working)?;
        }
        Ok(ids)
    }

    /// The answer to a repeated id must be one of the states it may be in.
    pub(super) fn repeated(&mut self, id: &str, allowed: &[OrderStatus]) -> Outcome {
        let status = self.answer(id)?.status;
        ensure(
            allowed.contains(&status),
            format!("the repeat of '{id}' was reported {status:?}, not {allowed:?}"),
        )
    }

    pub(super) fn refused(&mut self, id: &str) -> Outcome {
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
    pub(super) fn amend(
        &mut self,
        id: &str,
        price: Option<i64>,
        stop: Option<i64>,
    ) -> Result<u64, Failure> {
        let request = self.core.request();
        self.send(&HostToPluginMsg::OrderAmend {
            account: self.core.account().clone(),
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
pub(super) fn report_on(id: &str, message: &PluginToHostMsg) -> Option<OrderReport> {
    match message {
        PluginToHostMsg::OrderReport(report) if report.id.as_deref() == Some(id) => {
            Some(report.clone())
        }
        _ => None,
    }
}

/// The request a closing order was made for, as `flatten-7` and `flatten-7-2` for 7.
pub(super) fn closes_for(request: &BrokerRequest) -> Option<String> {
    let BrokerRequest::Place(Some(id)) = request else {
        return None;
    };
    let name = id.strip_prefix(FLATTEN_ID_PREFIX)?;
    name.split('-').next().map(str::to_string)
}

/// Rule 1: whatever a scenario did, an id reaches the broker at most once.
pub(super) fn ids_are_placed_once(broker: &mut dyn Broker) -> Outcome {
    let mut placed = BTreeSet::new();
    for request in broker.requests_received() {
        if let BrokerRequest::Place(Some(id)) = request {
            let twice = format!("'{id}' reached the broker more than once");
            ensure(placed.insert(id), twice)?;
        }
    }
    Ok(())
}

/// The venue's own flatten, or a closing order the plugin made for one.
pub(super) fn is_flatten(request: &BrokerRequest) -> bool {
    *request == BrokerRequest::Flatten || closes_for(request).is_some()
}

pub(super) fn flatten_id(request: u64) -> String {
    format!("{FLATTEN_ID_PREFIX}{request}")
}

pub(super) fn is_foreign(order: &OrderReport) -> bool {
    !order.own && order.role != Some(OrderRole::Close) && !order.status.is_final()
}

/// The status `orders` gives the order `id`.
pub(super) fn status_in(orders: &[OrderReport], id: &str) -> Option<OrderStatus> {
    let named = |order: &&OrderReport| order.id.as_deref() == Some(id);
    orders.iter().find(named).map(|order| order.status)
}
