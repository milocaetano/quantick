//! Watched locks on the real script engine, over a workspace's own drain:
//! whatever a lock does, the orders, the broker's requests, the messages and
//! the trading lock's day are what they are without it.

use quantick_engine::{Side, Trade};
use quantick_indicators::javascript::LockAnswer;
use quantick_paper::PaperAccount;
use quantick_paper::fake_broker::{TradeMode, broker};
use quantick_session::lock_watch::Answered;
use quantick_session::script_strategies::{
    ArmSpec, OrderQuantity, ScriptArm, SignalAction, SignalOrder,
};
use quantick_sources::feed_event::FeedEvent;
use quantick_trading::{Bracket, OrderIntent};
use rust_decimal::Decimal;

use super::lock_count_tests::{healthy, patient, timed_by};
use super::*;

/// Answers the newest one-second bar's close, so it tells which prints it saw.
pub(super) const CLOSE: &str = r#"lock("Close", { bars: { "1s": 1 } }, (ask) => {
  return { refuse: `close ${ask.bars["1s"][0].close}` };
});"#;

/// Every way a lock can answer or fail, and what its answers begin with.
pub(super) const LOCKS: [(&str, &str, &str); 6] = [
    ("refuses", CLOSE, "Refuse"),
    (
        "trims",
        r#"lock("Trim", {}, (ask) => ({ trim: 1, reason: "one" }));"#,
        "Trim",
    ),
    (
        "warns",
        r#"lock("Warn", {}, (ask) => ({ warn: "careful" }));"#,
        "Warn",
    ),
    (
        "throws",
        r#"lock("Throws", {}, (ask) => { throw new Error("broken"); });"#,
        "JS_THROWN",
    ),
    (
        "loops",
        r#"lock("Loops", {}, (ask) => { for (;;) {} });"#,
        "JS_OUT_OF_",
    ),
    (
        "hangs in a builtin",
        r#"lock("Joins", {}, (ask) => {
  const big = Array(1 << 16).fill("ab");
  for (;;) big.join(",");
});"#,
        "JS_OUT_OF_TIME",
    ),
];

/// When the prints start; a drain is told the time of its last one, so none
/// is late.
const START_MS: i64 = 1_798_460_000_000;

/// One print every 400 ms.
fn print(id: u64) -> Trade {
    let at = i64::try_from(id).expect("small test ids");
    Trade {
        agg_id: id,
        timestamp_ms: START_MS + at * 400,
        price: Decimal::from(100 + at),
        quantity: Decimal::ONE,
        side: Side::Buy,
    }
}

pub(super) fn account(desk: &mut Desk) -> &mut PaperAccount {
    let tab = desk.runtime.active_tab_mut();
    tab.paper.account_mut().borrow_mut()
}

/// Watch `source`, waiting out the scripts an earlier one left stuck.
fn watch(desk: &mut Desk, source: &str) {
    let deadline = Instant::now() + Duration::from_secs(60);
    let file = desk.dir.join(quantick_stores::watched_locks::FILE);
    desk.runtime.watched_locks.open(&file);
    while let Err(error) =
        (desk.runtime.watched_locks).watch("watched.js", source, None, None, false)
    {
        assert!(Instant::now() < deadline, "{source}: {error}");
        std::thread::sleep(Duration::from_millis(5));
    }
}

pub(super) fn live(desk: &mut Desk, ids: std::ops::RangeInclusive<u64>) {
    crate::metrics::pin_wall_clock(Some(print(*ids.end()).timestamp_ms));
    let batch = FeedEvent::LiveBatch(ids.map(print).collect());
    let tab = desk.runtime.active_tab_mut();
    tab.port.events.push_back(batch);
    // The test feed never says it is connected, which would pause a strategy.
    tab.paper.set_trade_gate(None);
    desk.runtime.drain_tabs(&test_config());
}

/// A strategy that buys one on every closed bar of one print.
pub(super) fn arm(desk: &mut Desk) {
    let tab = desk.runtime.active_tab_mut();
    tab.flow_pane.spec.retain(TICK.of(1));
    tab.apply_spec_changes();
    tab.apply_spec_changes();
    let one = SignalAction::Order(SignalOrder {
        quantity: OrderQuantity::Fixed(Decimal::ONE),
        stop: Decimal::ZERO,
        gain: Decimal::ZERO,
    });
    let request = ScriptArm {
        pane_id: tab.flow_pane.id,
        script: "always.js",
        source: "strategy(\"always\");\nalert(\"Long\", { side: \"buy\" });",
        runtime: Some(crate::scripts::script_runtime()),
        spec: ArmSpec {
            action: one,
            ..ArmSpec::alarm(Side::Buy)
        },
    };
    let strategies = &mut tab.core.market.strategies;
    strategies.arm_script(request, Vec::new).expect("arms");
    while strategies.script_readings()[0].warming_up {
        std::thread::sleep(Duration::from_millis(1));
    }
}

/// Orders by every hand on `route` with `lock` watched, or counting, and all that
/// came of them, print by print.
pub(super) fn session(route: Option<TradeMode>, lock: Option<(&str, bool)>) -> (Desk, Vec<String>) {
    let mut desk = Desk::new();
    if let Some((source, counts)) = lock {
        if counts && route.is_none() {
            // Heard there, so a busy machine must not make it late.
            let file = desk.dir.join(quantick_stores::watched_locks::FILE);
            timed_by(&mut desk, patient, &file);
        }
        watch(&mut desk, source);
        let counted = desk
            .runtime
            .watched_locks
            .count("watched.js", counts, false);
        counted.expect("it is listed");
    }
    live(&mut desk, 1..=4);
    let script = route.map(|mode| {
        let (venue, script) = broker(mode);
        account(&mut desk).attach_broker(venue);
        script
    });
    let mut told = Vec::new();
    for step in 0_u64..6 {
        let first = 5 + step * 3;
        let account = self::account(&mut desk);
        let stop = Bracket::whole(Some(Decimal::from(50 + step)), None);
        let sent = match step {
            0 | 1 => account.try_place_intent(OrderIntent {
                bracket: stop,
                ..OrderIntent::market(Side::Buy, Decimal::from(3))
            }),
            2 => account.try_place_intent(OrderIntent::limit(
                Side::Buy,
                Decimal::ONE,
                Decimal::from(60),
            )),
            3 => {
                let resting = (account.working_orders().iter())
                    .find(|order| !order.is_protective())
                    .map(|order| order.id);
                Ok(resting.map_or_else(Vec::new, |id| {
                    account.amend_order_price(id, Decimal::from(70))
                }))
            }
            4 => account.try_reverse_position(Bracket::none()),
            _ => Ok(account.flatten()),
        };
        told.push(format!("{step} sent {sent:?}"));
        if step == 4 {
            arm(&mut desk);
        }
        live(&mut desk, first..=first + 2);
        let account = account_of(&desk);
        told.push(format!("{step} open {:?}", account.venue().position()));
        told.push(format!("{step} orders {:?}", account.working_orders()));
        told.push(format!(
            "{step} closed {:?}",
            account.venue().closed_trades()
        ));
        let words = self::account(&mut desk).take_toast();
        told.push(format!("{step} said {words:?}"));
        let report = desk.runtime.lock.handle.report();
        told.push(format!("{step} day {report:?}"));
        if let Some(script) = &script {
            let script = script.borrow();
            told.push(format!(
                "{step} asked {} {}",
                script.submits, script.flattens
            ));
        }
    }
    (desk, told)
}

fn account_of(desk: &Desk) -> &PaperAccount {
    std::borrow::Borrow::borrow(desk.runtime.active_tab().paper.account())
}

/// Drain until `count` answers are in.
fn answered(desk: &mut Desk, count: usize) {
    let deadline = Instant::now() + Duration::from_secs(60);
    while desk.runtime.watched_locks.watch.after(0).count() < count {
        assert!(Instant::now() < deadline, "no answer came");
        desk.runtime.drain_tabs(&test_config());
        std::thread::sleep(Duration::from_millis(1));
    }
}

#[test]
fn no_watched_lock_changes_an_order_a_message_or_the_day() {
    let _healthy = healthy();
    for route in [None, Some(TradeMode::Demo), Some(TradeMode::Real)] {
        let (_, without) = session(route, None);
        for (name, source, expected) in LOCKS {
            let (mut desk, with) = session(route, Some((source, false)));
            for (with, without) in with.iter().zip(&without) {
                assert_eq!(with, without, "{name} on {route:?}");
            }
            assert_eq!(with.len(), without.len());
            answered(&mut desk, 4);
            let said = |answered: &Answered| match &answered.answer {
                Ok(answer) => format!("{answer:?}"),
                Err(fault) => fault.code.to_owned(),
            };
            let all: Vec<String> = desk
                .runtime
                .watched_locks
                .watch
                .after(0)
                .map(said)
                .collect();
            let as_expected = all.iter().any(|said| said.starts_with(expected));
            assert!(as_expected, "{name} on {route:?}: {all:?}");
        }
    }
}

#[test]
fn a_strategys_order_is_asked_on_the_print_that_sent_it() {
    let _healthy = healthy();
    let mut desk = Desk::new();
    watch(&mut desk, CLOSE);
    live(&mut desk, 1..=8);
    arm(&mut desk);
    live(&mut desk, 9..=11);
    answered(&mut desk, 1);
    let answers = desk.runtime.watched_locks.watch.after(0);
    let told: Vec<String> = answers
        .map(|answered| {
            let Ok(LockAnswer::Refuse(why, _)) = &answered.answer else {
                panic!("{answered:?}");
            };
            // The last price the account saw is the print that sent the order.
            assert_eq!(
                Ok(why.clone()),
                (answered.ask.last.clone()).map(|last| format!("close {last}")),
            );
            why.clone()
        })
        .collect();
    assert!(!told.is_empty() && told.len() <= 3, "{told:?}");
}
