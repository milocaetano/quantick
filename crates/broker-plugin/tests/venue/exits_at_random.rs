//! Many random sequences against a broker held in memory: no close that leaves on a
//! complete and current position turns it round, and the book ends where the broker is.
//!
//! The risks the contract accepts are left out, each by name where it is:
//! - `UNHEARD`: a resting order filled and the plugin has not said so yet, so the
//!   position was not current when the close left;
//! - `BESIDE`: a resting order fills while a close is on its way;
//! - `LATE`: an exit goes 6 s after one that is not finished. Answers come sooner
//!   here, and the test asserts that this never happened;
//! - `HALT`: the kill switch waits for no close. It is not pressed here;
//! - `ELSEWHERE`: somebody else trades the account. Nobody does here.

use std::collections::VecDeque;

use quantick_engine::Side;
use quantick_plugin_protocol::{
    HostToPluginMsg, OrderKind, OrderPlace, OrderReport, OrderRole, OrderSide, OrderStatus,
    PluginToHostMsg,
};
use quantick_trading::{CloseAmount, OrderIntent, VenueEvent, VenueNotice};

use crate::rig::{PRICE, Rig, closing, dec, exits_said, position, report};

/// How long the plugin may keep what it has to say.
const LATEST_MS: i64 = 1_000;

/// Marsaglia's xorshift: the same numbers every time.
struct Random(u64);

impl Random {
    fn below(&mut self, end: u64) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0 % end
    }

    fn size(&mut self) -> i64 {
        i64::try_from(self.below(4)).unwrap() + 1
    }
}

struct Broker {
    rig: Rig,
    net: i64,
    resting: Vec<OrderPlace>,
    /// What the plugin has not said yet, and since when something waits.
    unsaid: VecDeque<PluginToHostMsg>,
    since_ms: i64,
    /// `UNHEARD` fills among them.
    unheard: usize,
    /// How much of what the venue sent was carried out.
    done: usize,
    /// Closes that left on a current position.
    judged: usize,
}

fn signed(side: OrderSide, quantity: i64) -> i64 {
    match side {
        OrderSide::Buy => quantity,
        OrderSide::Sell => -quantity,
    }
}

fn whole(order: &OrderPlace) -> i64 {
    i64::try_from(order.quantity).unwrap()
}

impl Broker {
    fn new() -> Self {
        let rig = Rig::ready();
        let done = rig.log.len();
        Self {
            since_ms: rig.now_ms,
            rig,
            net: 0,
            resting: Vec::new(),
            unsaid: VecDeque::new(),
            unheard: 0,
            done,
            judged: 0,
        }
    }

    fn tell(&mut self, message: PluginToHostMsg) {
        if self.unsaid.is_empty() {
            self.since_ms = self.rig.now_ms;
        }
        self.unsaid.push_back(message);
    }

    fn tell_order(&mut self, row: OrderReport) {
        self.tell(PluginToHostMsg::OrderReport(row));
    }

    /// Carry out at once what the venue sent, and answer later.
    fn carry_out(&mut self) {
        while let Some((_, message)) = self.rig.log.get(self.done).cloned() {
            self.done += 1;
            match message {
                HostToPluginMsg::OrderPlace(order) if order.kind == OrderKind::Market => {
                    let after = self.net + signed(order.side, whole(&order));
                    if order.role == OrderRole::Close && self.unheard == 0 {
                        self.judged += 1;
                        assert!(
                            after.abs() < self.net.abs() && after * self.net >= 0,
                            "{} became {after}",
                            self.net
                        );
                    }
                    self.net = after;
                    self.tell_order(report(&order, OrderStatus::Filled, whole(&order)));
                    self.tell(PluginToHostMsg::PositionReport(position(after)));
                }
                HostToPluginMsg::OrderPlace(order) => {
                    self.tell_order(report(&order, OrderStatus::Working, 0));
                    self.resting.push(order);
                }
                HostToPluginMsg::OrderCancel { request, id, .. } => {
                    let at = self.resting.iter().position(|order| order.id == id);
                    self.tell(PluginToHostMsg::RequestResult {
                        request,
                        ok: at.is_some(),
                        reason: None,
                        text: None,
                    });
                    if let Some(at) = at {
                        let order = self.resting.remove(at);
                        self.tell_order(report(&order, OrderStatus::Cancelled, 0));
                    }
                }
                HostToPluginMsg::Flatten { request, .. } => self.flatten(request),
                HostToPluginMsg::ExecSnapshotRequest { request, symbol } => {
                    let working = |order: &OrderPlace| report(order, OrderStatus::Working, 0);
                    self.tell(PluginToHostMsg::ExecSnapshot {
                        request,
                        symbol,
                        orders: self.resting.iter().map(working).collect(),
                        position: position(self.net),
                        complete: true,
                    });
                }
                _ => {}
            }
        }
    }

    fn flatten(&mut self, request: u64) {
        for order in std::mem::take(&mut self.resting) {
            self.tell_order(report(&order, OrderStatus::Cancelled, 0));
        }
        let open = std::mem::take(&mut self.net);
        if open != 0 {
            let id = format!("flatten-{request}");
            let mut row = closing(&id, OrderStatus::Filled, open.abs(), open.abs());
            if open < 0 {
                row.side = OrderSide::Buy;
            }
            self.tell_order(row);
            self.tell(PluginToHostMsg::PositionReport(position(0)));
        }
        self.tell(PluginToHostMsg::FlattenResult {
            request,
            sent: true,
            orders: Vec::new(),
            reason: None,
            text: None,
        });
    }

    /// A resting order fills. Not `BESIDE` a close: the venue counts one until its
    /// report was heard.
    fn fill_a_resting_order(&mut self) {
        if self.resting.is_empty() || self.rig.core.closes_in_flight() > 0 {
            return;
        }
        let order = self.resting.remove(0);
        self.net += signed(order.side, whole(&order));
        self.unheard += 1;
        self.tell_order(report(&order, OrderStatus::Filled, whole(&order)));
        self.tell(PluginToHostMsg::PositionReport(position(self.net)));
    }

    /// The plugin says all it has. The venue may answer each with a message.
    fn say_all(&mut self) {
        while let Some(message) = self.unsaid.pop_front() {
            let filled = matches!(&message, PluginToHostMsg::OrderReport(row)
                if row.kind == OrderKind::Limit && row.status == OrderStatus::Filled);
            // Heard from here on, whatever the venue sends in the same breath.
            self.unheard -= usize::from(filled);
            let events = self.rig.say(message);
            assert_on_time(&events);
            self.carry_out();
        }
    }

    fn step(&mut self, random: &mut Random) {
        let side = if random.below(2) == 0 {
            Side::Buy
        } else {
            Side::Sell
        };
        let size = random.size();
        let market = OrderIntent::market(side, dec(size));
        let limit = OrderIntent::limit(side, dec(size), dec(PRICE));
        let some = CloseAmount::Partial(dec(size));
        let events = match random.below(9) {
            0 | 1 => self.rig.press(|core| core.submit(market)),
            2 => self.rig.press(|core| core.submit(limit)),
            3 | 4 => self.rig.press(|core| core.close(some)),
            5 => self.rig.press(|core| core.close(CloseAmount::All)),
            6 => self.rig.press(|core| core.flatten()),
            7 => {
                let first = self.rig.core.working_orders().first().map(|order| order.id);
                first.map_or(Vec::new(), |id| self.rig.cancel(id))
            }
            _ => {
                self.fill_a_resting_order();
                Vec::new()
            }
        };
        assert_on_time(&events);
        self.carry_out();
        let ms = i64::try_from(random.below(500)).unwrap();
        self.pass(ms);
        if random.below(3) == 0 || self.rig.now_ms - self.since_ms >= LATEST_MS {
            self.say_all();
        }
    }

    fn pass(&mut self, ms: i64) {
        let events = self.rig.after(ms);
        assert_on_time(&events);
        self.carry_out();
        self.rig.say(PluginToHostMsg::Pong { seq: 0 });
        self.carry_out();
    }

    fn settle(&mut self) {
        for _ in 0..8 {
            self.say_all();
            self.pass(LATEST_MS);
        }
        self.say_all();
    }
}

/// Not `LATE`.
fn assert_on_time(events: &[VenueEvent]) {
    assert!(
        !exits_said(events).contains(&&VenueNotice::SecondClose),
        "{events:?}"
    );
}

#[test]
fn no_close_on_a_current_position_turns_it_round() {
    let mut judged = 0;
    for seed in 1..=60 {
        let mut random = Random(0x9E37_79B9_7F4A_7C15_u64.wrapping_mul(seed));
        let mut broker = Broker::new();
        for _ in 0..200 {
            broker.step(&mut random);
        }
        broker.settle();
        assert_eq!(broker.rig.net(), dec(broker.net), "seed {seed}");
        assert_eq!(broker.rig.core.closes_in_flight(), 0, "seed {seed}");
        judged += broker.judged;
    }
    assert!(judged > 200, "only {judged} closes were judged");
}
