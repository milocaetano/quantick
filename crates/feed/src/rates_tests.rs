use super::*;
use quantick_trading::Currency;
use rust_decimal::Decimal;

fn pair() -> RatePair {
    RatePair {
        from: Currency::new("USDT").expect("code"),
        to: Currency::new("BRL").expect("code"),
        venue: "venue".to_owned(),
        symbol: "USDTBRL".to_owned(),
    }
}

fn bar(open_time: i64, close: i64) -> Bar {
    Bar {
        open_time,
        close_time: open_time + DAY_MS - 1,
        open: Decimal::ONE,
        high: Decimal::ONE,
        low: Decimal::ONE,
        close: Decimal::new(close, 2),
        buy_volume: Decimal::ZERO,
        sell_volume: Decimal::ZERO,
        trade_count: 1,
    }
}

#[test]
fn each_daily_close_is_the_rate_of_its_utc_day_and_a_fetch_adds_to_the_store() {
    let scratch = crate::scratch::ScratchDir::new("rates-store");
    let path = scratch.path().join("rates.csv");
    // 2026-11-20 at 00:00 UTC.
    let day = 20_777 * DAY_MS;
    let open = bar(day + 2 * DAY_MS, 1);
    let bars = vec![bar(day, 581), bar(day + DAY_MS, 579), open];
    write(&path, &[(pair(), bars)], day + 2 * DAY_MS + 5);
    assert_eq!(
        std::fs::read_to_string(&path).unwrap(),
        "# quantick-rates v1\n2026-11-20,USDT,BRL,5.81\n2026-11-21,USDT,BRL,5.79\n",
        "the 22nd's candle is still open: its last price is no close"
    );
    let later = day + 3 * DAY_MS;
    write(&path, &[(pair(), vec![bar(day + 2 * DAY_MS, 580)])], later);
    assert!(
        std::fs::read_to_string(&path)
            .unwrap()
            .ends_with("2026-11-21,USDT,BRL,5.79\n2026-11-22,USDT,BRL,5.8\n"),
        "a later fetch adds the day once it closed"
    );
    std::fs::write(&path, "not a store").unwrap();
    write(&path, &[(pair(), vec![bar(day, 581)])], later);
    assert_eq!(
        std::fs::read_to_string(&path).unwrap(),
        "not a store",
        "a store that does not parse is never written over"
    );
}

#[test]
fn a_session_that_writes_no_store_leaves_the_rates_alone() {
    let scratch = crate::scratch::ScratchDir::new("rates-refused");
    let path = scratch.path().join("rates.csv");
    let _refused = quantick_workspace::write_refusal::refuse_test_writes();
    write(&path, &[(pair(), vec![bar(0, 581)])], 2 * DAY_MS);
    assert!(!path.exists());
}

#[tokio::test]
async fn a_rate_whose_venue_no_plugin_serves_is_missing_and_says_so() {
    let missing = daily_closes(&pair()).await.expect_err("no plugin");
    assert_eq!(missing.to_string(), "no plugin that is on serves 'venue'");
}
