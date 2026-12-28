#![allow(warnings)]
#![allow(
    clippy::all,
    clippy::pedantic,
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic
)]
//! Random stop edits under random lock rules, one line each, for old against new.
use quantick_engine::civil::CivilDate;
use quantick_engine::{Side, Trade};
use quantick_paper::PaperAccount;
use quantick_paper::trading_lock::*;
use quantick_trading::*;
use rust_decimal::Decimal;
use std::fmt::Write as _;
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
type Parts = Vec<(Option<i64>, Option<i64>, i64)>;
fn parts(r: &mut R) -> Parts {
    let n = [0, 1, 1, 2, 2, 3][r.n(6) as usize];
    (0..n)
        .map(|_| {
            (
                if r.n(3) == 0 { None } else { Some(1 + r.n(3)) },
                if r.n(4) == 0 {
                    None
                } else {
                    Some([1, 3, 5, 8, 20, 90][r.n(6) as usize])
                },
                1 + r.n(9),
            )
        })
        .collect()
}
fn bracket(p: &Parts, s: i64, at: i64) -> Option<Bracket> {
    if p.is_empty() {
        return Some(Bracket::none());
    }
    if p.len() == 1 && p[0].0.is_none() {
        return Some(Bracket::whole(
            p[0].1.map(|x| d(at - s * x)),
            Some(d(at + s * p[0].2)),
        ));
    }
    Bracket::ladder(
        &p.iter()
            .map(|(q, st, g)| ExitPart {
                quantity: q.map(d),
                stop_loss: st.map(|x| d(at - s * x)),
                take_profit: Some(d(at + s * g)),
            })
            .collect::<Vec<_>>(),
    )
    .ok()
}
#[test]
fn trace() {
    let mut out = String::new();
    for seed in 1..=40_000u64 {
        let mut r = R(seed.wrapping_mul(0x9E3779B97F4A7C15) | 1);
        for _ in 0..5 {
            r.n(2);
        }
        let dir = ScratchDir::new("edit-diff");
        let mut a = PaperAccount::with_trades_dir(dir.path().join("p"));
        a.set_symbol("X");
        let p = |n: u64, v: i64| Trade {
            agg_id: n,
            timestamp_ms: n as i64 * 1000,
            price: d(v),
            quantity: d(1),
            side: Side::Buy,
        };
        a.seed(&p(0, 1000));
        let s = if r.n(2) == 0 { 1 } else { -1 };
        let side = if s > 0 { Side::Buy } else { Side::Sell };
        let (held, q) = (r.n(2) == 0, 1 + r.n(4));
        let from = parts(&mut r);
        let at = if held { 1000 } else { 1000 - s * 10 };
        let Some(b) = bracket(&from, s, at) else {
            continue;
        };
        a.set_lock_asset("X");
        let i = if held {
            OrderIntent::market(side, d(q))
        } else {
            OrderIntent::limit(side, d(q), d(at))
        };
        a.place_intent(i.with_bracket(b));
        a.on_trade(&p(1, 1000));
        let mut rules = LockRules {
            mode: if r.n(4) == 0 {
                LockMode::Warn
            } else {
                LockMode::Refuse
            },
            ..LockRules::default()
        };
        rules.stop.enabled = r.n(3) == 0;
        rules.stop.max_points_per_contract = d(10);
        rules.daily_loss.enabled = r.n(3) != 0;
        rules.daily_loss.limit_points = d(8 + r.n(40));
        rules.daily_loss.contract_margin_points = d(1);
        rules.daily_loss.final_contract_points = d(1);
        rules.auto_flatten.enabled = false;
        rules.auto_flatten.overshoot_points = d(2);
        let head = format!(
            "{seed}|held {held} q{q} s{s} {from:?}|{:?} stop {} limit {:?}",
            rules.mode,
            rules.stop.enabled,
            rules
                .daily_loss
                .enabled
                .then_some(rules.daily_loss.limit_points)
        );
        let lock = LockHandle::new(TradingLock::new(rules, None));
        lock.tell(0, CivilDate::from_ymd(2026, 12, 3), ClockTime::hm(9, 0));
        a.set_trading_lock(lock.clone());
        a.set_lock_asset("X");
        if r.n(3) == 0 {
            let _ = lock.lock_now(a.lock_at());
        }
        let to = parts(&mut r);
        let whole = r.n(3) != 0 || held;
        let to: Parts = if whole {
            to.into_iter().take(1).map(|x| (None, x.1, x.2)).collect()
        } else if r.n(2) == 0 && !from.is_empty() {
            let mut t = from.clone();
            let k = r.n(t.len() as u64) as usize;
            t[k].1 = if r.n(2) == 0 {
                None
            } else {
                Some([2, 6, 30][r.n(3) as usize])
            };
            t
        } else {
            to
        };
        let Some(b) = bracket(&to, s, at) else {
            continue;
        };
        let ans = if held {
            a.set_position_bracket(b.stop_loss(), b.take_profit())
                .map(|e| e.len())
                .map_err(|e| e.rule)
        } else if let Some(o) = a.working_orders().first() {
            let id = o.id;
            a.set_order_bracket(id, b)
                .map(|e| e.len())
                .map_err(|e| e.rule)
        } else {
            continue;
        };
        let ans = match ans {
            Ok(_) => "goes".to_owned(),
            Err(e) => format!("REFUSED {e:?}"),
        };
        writeln!(
            out,
            "{head}|{to:?}|{ans}|{}",
            a.take_notice().map_or(String::new(), |n| n.words)
        )
        .unwrap();
    }
    std::fs::write(std::env::var("TRACE").unwrap(), out).unwrap();
}
