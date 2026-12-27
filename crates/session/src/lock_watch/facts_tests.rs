use std::path::PathBuf;

use quantick_engine::{Side, Trade};
use quantick_indicators::javascript::AskKind;
use quantick_paper::PaperAccount;
use quantick_paper::account::LockQuestion;
use quantick_paper::fake_broker::{TradeMode, broker};
use quantick_paper::trading_lock::{ClockTime, LockHandle, LockRules, TradingLock};
use quantick_trading::{ExitPart, OrderIntent};

use super::*;

fn points(value: i64) -> Decimal {
    Decimal::from(value)
}

fn print(agg_id: u64, price: i64) -> Trade {
    Trade {
        agg_id,
        timestamp_ms: i64::try_from(agg_id).expect("small test ids") * 1000,
        price: points(price),
        quantity: Decimal::ONE,
        side: Side::Buy,
    }
}

/// A simulator account that answers to a lock and records its questions,
/// marked at 100.
fn account() -> PaperAccount {
    let lock = LockHandle::new(TradingLock::new(LockRules::default(), None));
    let date = quantick_engine::civil::CivilDate::from_ymd(2026, 12, 28);
    lock.tell(0, date, ClockTime::hm(9, 0));
    let mut account = PaperAccount::with_trades_dir(PathBuf::new());
    account.set_symbol("LOCKX");
    account.set_trading_lock(lock);
    account.set_lock_asset("LOCKX");
    account.seed(&print(0, 100));
    account.record_lock_questions(true);
    account
}

/// One contract at each of `stops`.
fn rungs(stops: [i64; 2]) -> Bracket {
    let part = |stop| ExitPart {
        quantity: Some(Decimal::ONE),
        stop_loss: Some(points(stop)),
        take_profit: None,
    };
    Bracket::ladder(&stops.map(part)).expect("two parts")
}

fn place(account: &mut PaperAccount, intent: OrderIntent, bracket: Bracket) {
    let intent = OrderIntent { bracket, ..intent };
    account.try_place_intent(intent).expect("it goes");
}

fn only(account: &mut PaperAccount) -> LockQuestion {
    let mut asked = account.take_lock_questions().0;
    assert_eq!(asked.len(), 1, "{asked:?}");
    asked.remove(0)
}

fn told(stops: &[LockStop]) -> Vec<(i64, i64)> {
    let whole = |value: Decimal| i64::try_from(value).expect("whole points");
    (stops.iter())
        .map(|stop| (whole(stop.quantity), whole(stop.price)))
        .collect()
}

#[test]
fn an_order_is_told_with_what_was_known_before_it_went() {
    let mut account = account();
    let two = OrderIntent::market(Side::Buy, Decimal::TWO);
    place(&mut account, two, rungs([95, 90]));
    let first = ask(only(&mut account), Some(Decimal::ONE));
    assert_eq!(first.kind, AskKind::Entry);
    assert_eq!((first.side, first.quantity), (Side::Buy, Decimal::TWO));
    assert_eq!(told(&first.stops), [(1, 95), (1, 90)]);
    assert_eq!(first.price, Ok(points(100)));
    assert_eq!(first.position, Ok(None), "known flat");
    assert_eq!(first.orders, Ok(Vec::new()));
    assert_eq!(first.closing, Ok(0));
    assert_eq!(first.day.as_ref().map(|day| &*day.date), Ok("2026-12-28"));
    assert_eq!(missing(&first), []);

    account.on_trade(&print(1, 100));
    let rest = OrderIntent::limit(Side::Buy, Decimal::ONE, points(97));
    place(&mut account, rest, rungs([80, 70]));
    let second = ask(only(&mut account), None);
    let position = second.position.clone().expect("known").expect("long");
    assert_eq!(
        (position.side, position.quantity),
        (Side::Buy, Decimal::TWO)
    );
    let mut stops = told(&position.stops.expect("known"));
    stops.sort_unstable();
    assert_eq!(stops, [(1, 90), (1, 95)], "the ladder's own orders");
    assert_eq!(second.price, Ok(points(97)), "the order's own price");
    assert_eq!(second.last, Ok(points(100)));
    assert_eq!(second.time, Ok(1_000));
    assert_eq!(told(&second.stops), [(1, 80)], "fitted to the one contract");
    let named: Vec<_> = missing(&second).into_iter().map(|(name, _)| name).collect();
    assert_eq!(named, ["step"]);

    // Moved: the resting order is the one asked about, not one beside it.
    let id = (account.working_orders().iter())
        .find(|order| !order.is_protective())
        .expect("it rests")
        .id;
    account.amend_order_price(id, points(98));
    let moved = ask(only(&mut account), Some(Decimal::ONE));
    assert_eq!(moved.kind, AskKind::Reprice);
    assert_eq!(moved.orders, Ok(Vec::new()));

    // A ladder's own stop is the position's.
    let leg = (account.working_orders().iter())
        .find(|order| order.price == Some(points(95)))
        .expect("the nearer stop")
        .id;
    account.amend_order_price(leg, points(85));
    let loosened = ask(only(&mut account), Some(Decimal::ONE));
    assert_eq!(loosened.kind, AskKind::PositionStop);
    assert_eq!(told(&loosened.stops), [(1, 85)]);
    let orders = loosened.orders.expect("known");
    assert_eq!(orders.len(), 1);
    assert_eq!(orders[0].price, Ok(points(98)));
    assert_eq!(told(&orders[0].stops), [(1, 80)]);
}

#[test]
fn a_fact_the_account_does_not_know_stays_unknown() {
    let mut account = account();
    let one = OrderIntent::market(Side::Buy, Decimal::ONE);
    place(&mut account, one, Bracket::none());
    let known = only(&mut account);
    let blind = LockQuestion {
        price: Err(Unknown::NoPrice),
        position: Err(Unknown::OnlyLastRead),
        working: Ok(Vec::new()),
        unanswered_entries: Err(Unknown::OrderInDoubt),
        unanswered_others: Err(Unknown::OrderInDoubt),
        day: Err(Unknown::Day(DayUnknown::Unread(
            r"C:\Users\Somebody\trading-lock-day.toml: broken".to_owned(),
        ))),
        ..known
    };
    let ask = ask(blind, Some(Decimal::ONE));
    let told: Vec<(String, String)> = (missing(&ask).into_iter())
        .map(|(name, why)| (name, why.to_string()))
        .collect();
    let doubt = Unknown::OrderInDoubt.to_string();
    let expected = [
        ("price", Unknown::NoPrice.to_string()),
        ("position", Unknown::OnlyLastRead.to_string()),
        ("orders", doubt.clone()),
        ("closing", doubt),
        // No file name, and so no person's folder.
        ("day", "the saved day could not be read".to_owned()),
    ];
    assert_eq!(told, expected.map(|(name, why)| (name.to_owned(), why)));
}

#[test]
fn a_question_on_a_broker_names_no_account() {
    let mut account = account();
    let (venue, script) = broker(TradeMode::Real);
    script.borrow_mut().login = Some(9_876_543);
    script.borrow_mut().server = Some("Somewhere-Live7");
    account.attach_broker(venue);
    account.on_trade(&print(1, 100));
    let one = OrderIntent::market(Side::Buy, Decimal::ONE);
    place(&mut account, one, Bracket::whole(Some(points(95)), None));
    let told = format!("{:?}", ask(only(&mut account), None));
    for named in ["9876543", "9_876_543", "Somewhere"] {
        assert!(!told.contains(named), "{named} in {told}");
    }
}
