use quantick_engine::Side;
use quantick_trading::ClosedTrade;

use super::*;
use crate::trading_lock::{ClockTime, LockRules, TradingLock};
use quantick_engine::civil::CivilDate;

const fn at(route: Route, asset: &str) -> RouteAsset<'_> {
    RouteAsset { route, asset }
}

fn lock() -> LockHandle {
    let lock = LockHandle::new(TradingLock::new(LockRules::default(), None));
    let date = CivilDate::from_ymd(2026, 12, 28);
    lock.tell(0, date, ClockTime::hm(9, 0));
    lock
}

fn money(cents: i64, currency: &str) -> Option<CloseMoney> {
    Some(CloseMoney {
        point_value: Decimal::new(cents, 2),
        currency: currency.to_owned(),
    })
}

fn close(lock: &LockHandle, on: RouteAsset<'_>, symbol: &str, points: i64, of: Option<CloseMoney>) {
    let hundred = Decimal::ONE_HUNDRED;
    let trade = ClosedTrade {
        pnl_points: Decimal::from(points),
        ..ClosedTrade::new(Side::Buy, Decimal::ONE, hundred, hundred, 0, 1)
    };
    lock.record_close(on, &trade);
    lock.close_was(on, symbol, of);
}

/// The day on `route` in reais, with nothing to price a close that does not say.
fn day(lock: &LockHandle, route: Route) -> AccountDay {
    let brl = Currency::new("BRL").expect("a code");
    lock.account_day(route, &brl, |_| None, &CurrencyRules::default())
        .expect("a day")
}

fn reais(sum: i64) -> AccountDay {
    AccountDay {
        currency: "BRL".to_owned(),
        closed: Ok(Decimal::from(sum)),
        others: Vec::new(),
    }
}

#[test]
fn two_assets_add_up() {
    let lock = lock();
    let (win, wdo) = (at(Route::Real, "WIN"), at(Route::Real, "WDO"));
    close(&lock, win, "WINV26", -500, money(20, "BRL"));
    // Another contract of one asset, at its own point value.
    close(&lock, win, "INDV26", 10, money(100, "BRL"));
    close(&lock, wdo, "WDOV26", 3, money(1000, "BRL"));
    assert_eq!(day(&lock, Route::Real), reais(-60));
}

#[test]
fn another_currency_is_never_added_and_is_named() {
    let lock = lock();
    close(
        &lock,
        at(Route::Real, "WIN"),
        "WINV26",
        -500,
        money(20, "BRL"),
    );
    let btc = at(Route::Real, "BTC");
    close(&lock, btc, "BTCUSDT", -900, money(100, "USD"));
    let expected = AccountDay {
        others: vec!["USD".to_owned()],
        ..reais(-100)
    };
    assert_eq!(day(&lock, Route::Real), expected);
}

#[test]
fn real_never_adds_with_demo_or_the_simulator() {
    let lock = lock();
    let routes = [(Route::Real, -10), (Route::Demo, -20), (Route::Sim, -30)];
    for (route, points) in routes {
        let win = at(route, "WIN");
        close(&lock, win, "WINV26", points, money(100, "BRL"));
    }
    for (route, points) in routes {
        assert_eq!(day(&lock, route), reais(points), "{route:?}");
    }
}

#[test]
fn a_close_without_a_value_is_unknown_until_the_value_is_set() {
    let lock = lock();
    close(&lock, at(Route::Real, "WIN"), "WINV26", -5, None);
    let why = day(&lock, Route::Real).closed.expect_err("no value");
    assert!(why.contains("WINV26 has no point value"), "{why}");
    let brl = Currency::new("BRL").expect("a code");
    let book = |_: &str| money(100, "BRL");
    let priced = lock.account_day(Route::Real, &brl, book, &CurrencyRules::default());
    assert_eq!(priced, Ok(reais(-5)));
}
