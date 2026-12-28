#![allow(warnings)]
#![allow(clippy::all, clippy::pedantic, clippy::unwrap_used)]
//! Random entries whose first print gaps, trimmed by a lock or plain, over a
//! held position or none: once the next print came, no contract sent with a stop
//! is open without one, none sent without a stop was closed, none held before was.
//! Copy to crates/paper/tests/ and run with --test gap_diff. GAPS=0 turns the gap off.
use quantick_engine::civil::CivilDate;
use quantick_engine::{Side, Trade};
use quantick_paper::PaperAccount;
use quantick_paper::trading_lock::*;
use quantick_trading::*;
use rust_decimal::Decimal;
use std::collections::BTreeMap;
quantick_test_support::scratch!();
fn d(v: i64) -> Decimal {
    Decimal::from(v)
}
struct R(u64);
impl R {
    fn n(&mut self, k: u64) -> i64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        ((self.0 >> 11) % k) as i64
    }
}
fn br(r: &mut R, s: i64, at: i64, all: bool) -> Bracket {
    let n = 1 + r.n(4);
    let v: Vec<_> = (0..n)
        .map(|_| ExitPart {
            quantity: (r.n(5) != 0).then(|| d(1 + r.n(3))),
            stop_loss: (all || r.n(3) != 0).then(|| d(at - s * [3, 5, 9, 20][r.n(4) as usize])),
            take_profit: (r.n(3) != 0).then(|| d(at + s * (2 + r.n(9)))),
        })
        .filter(|p| !p.is_empty())
        .collect();
    Bracket::ladder(&v).unwrap_or(Bracket::none())
}
fn loose(a: &PaperAccount) -> Decimal {
    let Some(p) = a.venue().position() else {
        return d(0);
    };
    if p.stop_loss.is_some() {
        return d(0);
    }
    let covered: Decimal = a
        .working_orders()
        .iter()
        .filter(|o| o.role == OrderRole::StopLoss)
        .map(|o| o.quantity)
        .sum();
    (p.quantity - covered).max(d(0))
}
fn signed(a: &PaperAccount) -> Decimal {
    a.venue().position().map_or(d(0), |p| {
        if p.side == Side::Buy {
            p.quantity
        } else {
            -p.quantity
        }
    })
}
#[test]
fn gaps() {
    let gaps = std::env::var("GAPS").map_or(true, |v| v != "0");
    let mut bad = BTreeMap::<&str, (usize, String)>::new();
    let (mut ran, mut lost_runs, mut trims) = (0, 0, 0);
    for seed in 1..=20_000u64 {
        let mut r = R(seed.wrapping_mul(0x9E3779B97F4A7C15) | 1);
        for _ in 0..5 {
            r.n(2);
        }
        let dir = ScratchDir::new("gap-diff");
        let p = |n: u64, v: i64| Trade {
            agg_id: n,
            timestamp_ms: n as i64 * 1000,
            price: d(v),
            quantity: d(1),
            side: Side::Buy,
        };
        let s = if r.n(2) == 0 { 1 } else { -1 };
        let side = if s > 0 { Side::Buy } else { Side::Sell };
        let all = r.n(2) == 0;
        let held: i64 = [0i64, 0, 0, 1, 2, 3, -1, -2][r.n(8) as usize];
        let far = |r: &mut R, s: i64| {
            let v: Vec<_> = (0..1 + r.n(2))
                .map(|_| ExitPart {
                    quantity: Some(d(1)),
                    stop_loss: (all || r.n(2) == 0).then(|| d(1000 - s * (30 + r.n(9)))),
                    take_profit: Some(d(1000 + s * (30 + r.n(9)))),
                })
                .collect();
            if r.n(2) == 0 {
                Bracket::whole(v[0].stop_loss, v[0].take_profit)
            } else {
                Bracket::ladder(&v).unwrap()
            }
        };
        let hb = far(&mut r, if held > 0 { s } else { -s });
        let door = r.n(4);
        let q = 1 + r.n(6);
        let trig = if door == 1 { 1000 + s } else { 1000 };
        let b = br(&mut r, s, trig, all);
        let max = 1 + r.n(6);
        let gap = if gaps { r.n(26) - 13 } else { 0 };
        let fill = if door == 1 {
            trig + s * gap.abs()
        } else {
            1000 + gap
        };
        for locked in [false, true] {
            let mut a = PaperAccount::with_trades_dir(dir.path().join(format!("p{locked}")));
            a.set_symbol("X");
            a.set_lock_asset("X");
            a.seed(&p(0, 1000));
            if held != 0 {
                let hs = if held > 0 { side } else { side.opposite() };
                a.place_intent(OrderIntent::market(hs, d(held.abs())).with_bracket(hb));
                a.on_trade(&p(1, 1000));
            }
            let before = loose(&a);
            let had = signed(&a);
            if locked {
                let mut rules = LockRules::default();
                rules.max_size.enabled = true;
                rules.max_size.contracts = d(max);
                let l = LockHandle::new(TradingLock::new(rules, None));
                l.tell(0, CivilDate::from_ymd(2026, 12, 3), ClockTime::hm(9, 0));
                a.set_trading_lock(l);
                a.set_lock_asset("X");
            }
            let _ = a.take_notice();
            let sent = match door {
                0 => a.place_intent(OrderIntent::market(side, d(q)).with_bracket(b)),
                1 => a.place_intent(OrderIntent::stop(side, d(q), d(trig)).with_bracket(b)),
                2 => a.apply_strategy_command(Command::PlaceMarket {
                    side,
                    quantity: d(q),
                    bracket: b,
                }),
                _ => {
                    a.reverse_position(b);
                    Vec::new()
                }
            };
            let order = sent
                .iter()
                .find_map(|e| {
                    if let VenueEvent::Placed(o) = e {
                        Some(o.clone())
                    } else {
                        None
                    }
                })
                .or_else(|| {
                    let mut ids = vec![];
                    a.venue().in_flight_entries(&mut ids);
                    ids.first()
                        .and_then(|id| a.venue().in_flight_entry(*id))
                        .cloned()
                });
            let Some(order) = order else { continue };
            if order.quantity < d(q) && door != 3 {
                trims += 1;
            }
            ran += 1;
            let row = |a: &PaperAccount| {
                format!(
                    "{seed}: locked {locked} held {held} {hb:?} q{q} max {max} door {door} fill {fill}\n  sent {:?} {:?}\n  now {:?} {:?}",
                    order.quantity,
                    order.bracket.parts().collect::<Vec<_>>(),
                    a.venue().position(),
                    a.working_orders()
                        .iter()
                        .map(|o| (o.role, o.quantity, o.price))
                        .collect::<Vec<_>>()
                )
            };
            a.on_trade(&p(2, fill));
            let after_fill = signed(&a);
            // Straight from what was sent: only what opened can have lost a stop.
            let opened = if had * d(s) >= d(0) {
                order.quantity
            } else {
                (order.quantity - had.abs()).max(d(0))
            };
            let (mut passed, mut without) = (d(0), d(0));
            for part in order.bracket.fitted_parts(opened) {
                let k = part.quantity.unwrap_or_default();
                match part.stop_loss {
                    None => without += k,
                    Some(x) if (x - d(fill)) * d(s) > d(0) => passed += k,
                    _ => {}
                }
            }
            if order.bracket.is_empty() {
                without = opened;
            }
            let mut hit = |k: &'static str, t: String| {
                let e = bad.entry(k).or_insert((0, t));
                e.0 += 1;
            };
            if passed > d(0) {
                lost_runs += 1;
            }
            a.on_trade(&p(3, fill));
            let left = signed(&a);
            let survived = if had * d(s) > d(0) { before } else { d(0) };
            if left * d(s) > d(0) && loose(&a) > without + survived {
                hit(
                    if passed > d(0) {
                        "WITHOUT A STOP"
                    } else {
                        "OLDER: AN ADD REPLACED THE STOPS"
                    },
                    row(&a),
                );
            }
            // A stop exactly at the fill fires on the second print; those runs only check the cover.
            let at_fill = order
                .bracket
                .parts()
                .any(|x| x.stop_loss == Some(d(fill)) || x.take_profit == Some(d(fill)));
            if !at_fill && left != after_fill - d(s) * passed {
                hit("WRONG SIZE LEFT", row(&a));
            }
            let sign = left;
            for (n, v) in [(4, fill + r.n(40) - 20), (5, fill + 60), (6, fill - 60)] {
                a.on_trade(&p(n, v));
                if signed(&a) * sign < d(0) {
                    hit("OTHER SIDE OPENED", row(&a));
                }
            }
        }
    }
    println!(
        "RAN {ran}, trimmed {trims}, lost a stop {lost_runs}, BAD {:?}",
        bad.iter().map(|(k, v)| (*k, v.0)).collect::<Vec<_>>()
    );
    for (k, (n, row)) in &bad {
        println!("{k} {n}\n{row}");
    }
    assert!(bad.keys().all(|k| k.starts_with("OLDER")));
}
