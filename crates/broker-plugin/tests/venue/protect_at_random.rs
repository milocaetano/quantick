//! Many random sequences of entries with a stop, closes, refusals, silences and lost
//! links against a broker held in memory. Whatever happens, a set leaves only when each
//! order of the one before it is over or was acknowledged, never larger than what is
//! open, and on the closing side.
//!
//! Every fill is heard before the venue acts again: `exits_at_random` lists the risks of
//! a position that is behind.

use quantick_engine::Side;
use quantick_plugin_protocol::{
    HostToPluginMsg, OrderKind, OrderPlace, OrderReport, OrderRole, OrderSide, OrderStatus,
    PluginToHostMsg, ProtectPlace,
};
use quantick_trading::{Bracket, CloseAmount, OrderIntent};
use rust_decimal::Decimal;

use crate::rig::{LOGIN, PRICE, Rig, SYMBOL, dec, foreign, position, quote, report};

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
        i64::try_from(self.below(3)).unwrap() + 1
    }
}

struct Broker {
    rig: Rig,
    net: i64,
    /// Every order of every set, as it stands at the broker.
    legs: Vec<OrderReport>,
    /// The ids the trader looked for himself.
    checked: Vec<String>,
    done: usize,
    sets: usize,
}

fn step() -> PluginToHostMsg {
    let mut message = quote(SYMBOL, PRICE);
    if let PluginToHostMsg::QuoteReference { tick_size, .. } = &mut message {
        *tick_size = Some(dec(5));
    }
    message
}

fn whole(size: Decimal) -> i64 {
    i64::try_from(size).unwrap()
}

fn legs_of(set: &ProtectPlace) -> Vec<OrderReport> {
    let row = |id: &String, role, kind, price, stop_price| OrderReport {
        id: Some(id.clone()),
        own: true,
        side: set.side,
        kind,
        role: Some(role),
        quantity: set.quantity,
        price,
        stop_price,
        ..foreign("5501", OrderStatus::Working)
    };
    let stop = set.stop_id.as_ref().map(|id| {
        let (role, kind) = (OrderRole::Stop, OrderKind::Stop);
        row(id, role, kind, set.stop_limit, set.stop_price)
    });
    let target = set.target_id.as_ref().map(|id| {
        let (role, kind) = (OrderRole::Target, OrderKind::Limit);
        row(id, role, kind, set.target_price, None)
    });
    stop.into_iter().chain(target).collect()
}

impl Broker {
    fn new() -> Self {
        let mut rig = Rig::ready();
        rig.say(step());
        Self {
            done: rig.log.len(),
            rig,
            net: 0,
            legs: Vec::new(),
            checked: Vec::new(),
            sets: 0,
        }
    }

    fn judge(&mut self, set: &ProtectPlace) {
        self.sets += 1;
        let sent = legs_of(set);
        let over = |leg: &OrderReport| {
            // One alone may leave beside the other one, never beside its like.
            let beside = sent.len() == 1 && sent[0].role != leg.role;
            beside || leg.status.is_final() || self.checked.contains(leg.id.as_ref().unwrap())
        };
        assert!(self.legs.iter().all(over), "a second set: {:?}", self.legs);
        assert!(
            whole(set.quantity) <= self.net.abs(),
            "{set:?} at {}",
            self.net
        );
        assert_eq!(set.side == OrderSide::Sell, self.net > 0, "{}", self.net);
    }

    /// Carry out what the venue sent and answer it, but for what is refused or lost.
    fn carry_out(&mut self, random: &mut Random) {
        while let Some((_, message)) = self.rig.log.get(self.done).cloned() {
            self.done += 1;
            match message {
                HostToPluginMsg::OrderPlace(order) => self.trade(&order, random),
                HostToPluginMsg::ProtectPlace(set) => {
                    self.judge(&set);
                    let luck = random.below(8);
                    for mut leg in legs_of(&set) {
                        if luck == 0 {
                            leg.status = OrderStatus::Rejected;
                        }
                        self.legs.push(leg.clone());
                        if luck != 1 {
                            self.rig.order(leg);
                        }
                    }
                }
                HostToPluginMsg::OrderCancel { request, id, .. } => {
                    let refused = random.below(8) == 0;
                    self.rig.say(PluginToHostMsg::RequestResult {
                        request,
                        ok: !refused,
                        reason: None,
                        text: None,
                    });
                    if !refused {
                        self.end(&id, OrderStatus::Cancelled, 0);
                    }
                }
                HostToPluginMsg::Flatten { request, .. } => {
                    for id in self.live() {
                        self.end(&id, OrderStatus::Cancelled, 0);
                    }
                    // It closes nothing now and then.
                    let sent = random.below(3) > 0;
                    if sent {
                        self.net = 0;
                    }
                    self.rig.flatten_answer(request, sent, &[], None, None);
                }
                HostToPluginMsg::ExecSnapshotRequest { request, symbol } => {
                    let rows = self.legs.clone();
                    let net = position(self.net);
                    self.rig.answer_to(request, &symbol, &rows, net, true);
                }
                _ => {}
            }
        }
    }

    /// A market order, in one or two fills.
    fn trade(&mut self, order: &OrderPlace, random: &mut Random) {
        let size = whole(order.quantity);
        let signed = |size: i64| match order.side {
            OrderSide::Buy => size,
            OrderSide::Sell => -size,
        };
        if size > 1 && random.below(2) == 0 {
            self.net += signed(1);
            self.rig
                .order(report(order, OrderStatus::PartiallyFilled, 1));
            self.net += signed(size - 1);
        } else {
            self.net += signed(size);
        }
        self.rig.order(report(order, OrderStatus::Filled, size));
        self.rig
            .say(PluginToHostMsg::PositionReport(position(self.net)));
    }

    fn live(&self) -> Vec<String> {
        let live = self.legs.iter().filter(|leg| !leg.status.is_final());
        live.map(|leg| leg.id.clone().unwrap()).collect()
    }

    fn end(&mut self, id: &str, status: OrderStatus, filled: i64) {
        let live = |leg: &&mut OrderReport| leg.id.as_deref() == Some(id) && !leg.status.is_final();
        let Some(leg) = self.legs.iter_mut().find(live) else {
            return;
        };
        leg.status = status;
        leg.filled = dec(filled);
        leg.avg_price = (filled != 0).then(|| dec(PRICE));
        let row = leg.clone();
        self.rig.order(row);
    }

    /// The first live protective order fills, and the venue cancels the other.
    fn stop_out(&mut self) {
        let Some(id) = self.live().into_iter().next() else {
            return;
        };
        let leg = self.legs.iter().find(|leg| leg.id.as_ref() == Some(&id));
        let size = whole(leg.unwrap().quantity);
        if size != self.net.abs() {
            return;
        }
        // One on the wrong side adds to the position.
        self.net += match leg.unwrap().side {
            OrderSide::Buy => size,
            OrderSide::Sell => -size,
        };
        self.end(&id, OrderStatus::Filled, size);
        for other in self.live() {
            self.end(&other, OrderStatus::Cancelled, 0);
        }
        self.rig
            .say(PluginToHostMsg::PositionReport(position(self.net)));
    }

    fn step(&mut self, random: &mut Random) {
        let long = random.below(2) == 0;
        let away = if long { 1 } else { -1 };
        let side = if long { Side::Buy } else { Side::Sell };
        let stop = Some(dec(PRICE - away * 100));
        let target = (random.below(2) == 0).then(|| dec(PRICE + away * 100));
        let entry = OrderIntent::market(side, dec(random.size()));
        let size = dec(random.size());
        match random.below(10) {
            0..=3 => {
                let entry = entry.with_bracket(Bracket::whole(stop, target));
                self.rig.press(|core| core.submit(entry));
            }
            4 => {
                self.rig.press(|core| core.submit(entry));
            }
            5 => {
                self.rig
                    .press(|core| core.close(CloseAmount::Partial(size)));
            }
            6 => {
                self.rig.press(|core| core.protect_again());
            }
            7 => {
                self.rig.press(|core| core.flatten());
            }
            8 => self.stop_out(),
            _ => {
                self.rig.reconnect(100, LOGIN);
                self.rig.say(step());
            }
        }
        self.carry_out(random);
        self.pass(random);
        if !self.rig.in_doubt().is_empty() && random.below(3) == 0 {
            self.checked.extend(self.rig.in_doubt());
            self.rig.acknowledge();
        }
    }

    fn pass(&mut self, random: &mut Random) {
        for _ in 0..random.below(8) {
            self.rig.say(PluginToHostMsg::Pong { seq: 0 });
            self.rig.after(1_000);
            self.carry_out(random);
        }
    }
}

#[test]
fn no_set_leaves_beside_another_or_larger_than_the_position() {
    let mut sets = 0;
    for seed in 1..=60 {
        let mut random = Random(0x9E37_79B9_7F4A_7C15_u64.wrapping_mul(seed));
        let mut broker = Broker::new();
        for _ in 0..200 {
            broker.step(&mut random);
        }
        sets += broker.sets;
    }
    assert!(sets > 500, "only {sets} sets left");
}
