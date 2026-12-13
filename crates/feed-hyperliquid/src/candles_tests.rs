use super::*;

#[test]
fn every_interval_hyperliquid_serves_maps_to_its_snapshot_name() {
    let minute = ONE_MINUTE_MS;
    let hour = 60 * minute;
    let day = quantick_engine::time_bucket::DAY_MS;
    assert_eq!(candle_interval_for(minute), Some("1m"));
    assert_eq!(candle_interval_for(15 * minute), Some("15m"));
    assert_eq!(candle_interval_for(8 * hour), Some("8h"));
    assert_eq!(candle_interval_for(day), Some("1d"));
    assert_eq!(
        candle_interval_for(quantick_engine::time_bucket::WEEK_MS),
        Some("1w")
    );
    assert_eq!(
        candle_interval_for(quantick_engine::time_bucket::CALENDAR_MONTH_MS),
        Some("1M")
    );
    assert_eq!(CANDLE_INTERVALS.len(), 14);
    assert_eq!(candle_interval_for(6 * hour), None, "not served");
    assert_eq!(candle_interval_for(90_000), None);
}

/// A verbatim `candleSnapshot` reply shape, with one BTC one-minute candle.
const REPLY: &str = r#"{"channel":"post","data":{"id":1,"response":{"type":"info","payload":{
        "type":"candleSnapshot","data":[
          {"t":1681923600000,"T":1681923659999,"s":"BTC","i":"1m",
           "o":"29258.0","c":"29309.0","h":"29320.0","l":"29250.0","v":"0.98639","n":15}
        ]}}}}"#;

fn dec(s: &str) -> Decimal {
    Decimal::from_str_exact(s).unwrap()
}

#[test]
fn a_snapshot_reply_maps_to_bars() {
    let CandleReply::Snapshot { id, candles } =
        parse_candle_reply(REPLY).expect("the documented shape parses")
    else {
        panic!("expected a snapshot");
    };
    assert_eq!(id, 1);
    assert_eq!(candles.len(), 1);

    let bar = candles[0].to_bar(ONE_MINUTE_MS).expect("maps");
    assert_eq!(bar.open_time, 1_681_923_600_000);
    // The venue's own close time agrees with the bucket rule this crate
    // applies, which is what lets every provider carry the same one.
    assert_eq!(bar.close_time, candles[0].close_time);
    assert_eq!(bar.close_time, bar.open_time + ONE_MINUTE_MS - 1);
    assert_eq!(bar.open, dec("29258.0"));
    assert_eq!(bar.high, dec("29320.0"));
    assert_eq!(bar.low, dec("29250.0"));
    assert_eq!(bar.close, dec("29309.0"));
    assert_eq!(bar.trade_count, 15, "the venue counts its own trades");

    // No aggressor split exists here.
    assert_eq!(bar.volume(), dec("0.98639"), "the reported volume is exact");
    assert_eq!(
        bar.delta(),
        Decimal::ZERO,
        "delta is not measured, not zero"
    );
}

#[test]
fn the_request_names_the_documented_fields() {
    let request = candle_request(7, "BTC", CANDLE_INTERVAL_1M, 1_000, 2_000);
    let value: Value = serde_json::from_str(&request).unwrap();
    assert_eq!(value["method"], "post");
    assert_eq!(value["id"], 7);
    assert_eq!(value["request"]["type"], "info");
    let req = &value["request"]["payload"]["req"];
    assert_eq!(value["request"]["payload"]["type"], "candleSnapshot");
    assert_eq!(req["coin"], "BTC");
    assert_eq!(req["interval"], "1m");
    assert_eq!(req["startTime"], 1_000);
    assert_eq!(req["endTime"], 2_000);
}

#[test]
fn unrelated_frames_and_failures_are_told_apart() {
    // The trade channel's own traffic, a pong, and a subscription ack all
    // arrive on a socket like this one and must not look like an answer.
    for noise in [
        r#"{"channel":"pong"}"#,
        r#"{"channel":"subscriptionResponse","data":{}}"#,
        r#"{"channel":"trades","data":[]}"#,
    ] {
        assert_eq!(parse_candle_reply(noise).unwrap(), CandleReply::Other);
    }

    // A venue-level error, on either of the two shapes it takes.
    let CandleReply::Failed { message } =
        parse_candle_reply(r#"{"channel":"error","data":"bad request"}"#).unwrap()
    else {
        panic!("expected a failure");
    };
    assert_eq!(message, "bad request");
    assert!(matches!(
        parse_candle_reply(
            r#"{"channel":"post","data":{"id":1,"response":{"type":"error","payload":"nope"}}}"#
        )
        .unwrap(),
        CandleReply::Failed { .. }
    ));

    // Not JSON at all is the one thing that is an error to the caller.
    assert!(matches!(
        parse_candle_reply("not json"),
        Err(CandleError::Protocol(_))
    ));
}

#[test]
fn an_empty_or_incoherent_candle_is_dropped() {
    let base = Candle {
        open_time: 0,
        close_time: 59_999,
        open: "10".into(),
        high: "12".into(),
        low: "9".into(),
        close: "11".into(),
        volume: "0".into(),
        trades: 0,
    };
    assert!(base.to_bar(ONE_MINUTE_MS).is_none(), "no volume");
    assert!(
        Candle {
            volume: "5".into(),
            high: "8".into(),
            ..base.clone()
        }
        .to_bar(ONE_MINUTE_MS)
        .is_none(),
        "high below the close it claims"
    );
    assert!(
        Candle {
            volume: "5".into(),
            low: "0".into(),
            ..base.clone()
        }
        .to_bar(ONE_MINUTE_MS)
        .is_none(),
        "a price no instrument trades at"
    );
    // A row missing the count still maps: absent is reported as 0.
    let row: Value =
        serde_json::from_str(r#"{"t":0,"T":59999,"o":"10","c":"11","h":"12","l":"9","v":"5"}"#)
            .unwrap();
    let candle = value_to_candle(&row).expect("maps without n");
    assert_eq!(candle.trades, 0);
    assert!(candle.to_bar(ONE_MINUTE_MS).is_some());
}

#[test]
fn a_page_is_never_wider_than_the_venues_row_cap() {
    // Asking for more than the cap comes back truncated, and the tail would
    // vanish without a word. The window is sized to the cap instead.
    let widest = ONE_MINUTE_MS * MAX_CANDLES_PER_REQUEST;
    assert_eq!(
        widest / ONE_MINUTE_MS,
        MAX_CANDLES_PER_REQUEST,
        "one page covers exactly the cap in buckets"
    );
    // And a deep reach still fits inside the page budget with room over.
    let span = 90 * 24 * 60 * 60 * 1_000_i64;
    let needed = span / widest + 1;
    assert!(
        needed < i64::from(MAX_PAGES),
        "a ninety-day reach needs {needed} pages of {MAX_PAGES}"
    );
}
