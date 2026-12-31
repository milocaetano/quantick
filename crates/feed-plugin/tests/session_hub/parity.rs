//! What a built-in feed tells the chart, said by a plugin. The plugin's lines
//! are written as they cross the wire.

use quantick_orderbook::{BookCoverage, DepthResyncReason};
use quantick_sources::config::HistoryBoundary;
use quantick_sources::day_reference::DayReference;
use quantick_sources::feed_event::{FeedContinuity, FeedGap};

use quantick_feed_plugin::PluginSubscription;

use super::*;

const DAY: i64 = 86_400_000;

async fn tab() -> (PluginSessionHub, FakePluginPeer, PluginSubscription) {
    let caps = PluginCapabilitiesWire {
        book_capture: true,
        history_paging: true,
        ohlcv_history: true,
        ..PluginCapabilitiesWire::default()
    };
    let (hub, mut peer) = start_authenticated_hub("venue", caps).await;
    let tab = hub.subscribe("BTC", Some(100)).expect("tab");
    let _ = peer.recv().await;
    (hub, peer, tab)
}

async fn say(peer: &mut FakePluginPeer, line: &str) {
    peer.send_raw(line.as_bytes()).await;
}

fn prints(times: &[i64]) -> String {
    let print = |at: &i64| format!(r#"{{"timestamp_ms":{at},"price":"1","quantity":"1"}}"#);
    times.iter().map(print).collect::<Vec<_>>().join(",")
}

async fn continuity(tab: &mut PluginSubscription) -> FeedContinuity {
    match next_event(&mut tab.events).await {
        FeedEvent::Continuity(continuity) => continuity,
        _ => panic!("expected a continuity event"),
    }
}

/// Asks for a page older than 100 ms and returns the times the chart is handed.
async fn page(
    peer: &mut FakePluginPeer,
    tab: &mut PluginSubscription,
    times: &[i64],
    extra: &str,
) -> Vec<i64> {
    let ask = SubscriberCommand::LoadOlder {
        before_ms: 100,
        count: 10,
    };
    tab.commands.send(ask).await.expect("asked");
    let HostToPluginMsg::LoadOlder { request_id, .. } = peer.recv().await else {
        panic!("expected load_older");
    };
    say(
        peer,
        &format!(
            r#"{{"type":"history_prepended","request_id":{request_id},"symbol":"BTC","trades":[{}]{extra}}}"#,
            prints(times)
        ),
    )
    .await;
    match next_event(&mut tab.events).await {
        FeedEvent::HistoryPrepended(trades) => trades.iter().map(|t| t.timestamp_ms).collect(),
        _ => panic!("expected an older page"),
    }
}

async fn candles(
    peer: &mut FakePluginPeer,
    tab: &mut PluginSubscription,
    extra: &str,
) -> OhlcvSlice {
    let ask = SubscriberCommand::FetchOhlcv {
        interval_ms: 60_000,
        span_ms: 60_000,
        before_ms: None,
    };
    tab.commands.send(ask).await.expect("asked");
    let HostToPluginMsg::FetchOhlcv { request_id, .. } = peer.recv().await else {
        panic!("expected fetch_ohlcv");
    };
    say(
        peer,
        &format!(
            r#"{{"type":"ohlcv_history","request_id":{request_id},"symbol":"BTC","interval_ms":60000,"candles":[],"is_last":true{extra}}}"#
        ),
    )
    .await;
    match next_event(&mut tab.events).await {
        FeedEvent::OhlcvHistory { slice, .. } => slice,
        _ => panic!("expected candles"),
    }
}

async fn day_reference(tab: &mut PluginSubscription) -> Option<DayReference> {
    match next_event(&mut tab.events).await {
        FeedEvent::DayReference(reference) => reference,
        _ => panic!("expected the day reference"),
    }
}

async fn enable_book(peer: &mut FakePluginPeer, tab: &PluginSubscription) {
    let on = SubscriberCommand::SetBookCapture {
        enabled: true,
        initial_generation: 1,
    };
    tab.commands.send(on).await.expect("book on");
    let _ = peer.recv().await;
}

const BOOK: &str = r#"{"type":"book_snapshot","symbol":"BTC","timestamp_ms":5,"bids":[{"price":"1","quantity":"1"}],"asks":[{"price":"2","quantity":"1"}]"#;

async fn next_status(tab: &mut PluginSubscription) -> DepthStatus {
    loop {
        if let DepthEvent::Status { status, .. } = next_book_event(&mut tab.book_events).await {
            return status;
        }
    }
}

async fn next_coverage(tab: &mut PluginSubscription) -> BookCoverage {
    loop {
        if let DepthEvent::Snapshot { snapshot, .. } = next_book_event(&mut tab.book_events).await {
            return snapshot.coverage();
        }
    }
}

#[tokio::test]
async fn a_plugin_that_sends_nothing_new_gets_what_it_got_before() {
    let (_hub, mut peer, mut tab) = tab().await;

    say(
        &mut peer,
        r#"{"type":"tape_gap","symbol":"BTC","from_ms":1,"to_ms":9}"#,
    )
    .await;
    let gap = FeedGap {
        from_ms: 1,
        to_ms: 9,
    };
    assert_eq!(continuity(&mut tab).await, FeedContinuity::unrecorded(gap));

    // A print of the boundary's millisecond is still dropped.
    assert_eq!(page(&mut peer, &mut tab, &[90, 100], "").await, [90]);
    assert_eq!(
        candles(&mut peer, &mut tab, "").await,
        OhlcvSlice::Last { complete: true }
    );

    // `open` was never read; the previous close is the reference.
    say(
        &mut peer,
        &format!(r#"{{"type":"quote_reference","symbol":"BTC","timestamp_ms":{DAY},"prev_close":"7","open":"8"}}"#),
    )
    .await;
    assert_eq!(
        day_reference(&mut tab).await,
        Some(DayReference::previous_settlement(
            Decimal::new(7, 0),
            DAY,
            2 * DAY
        ))
    );

    enable_book(&mut peer, &tab).await;
    say(&mut peer, &format!("{BOOK}}}")).await;
    assert_eq!(next_coverage(&mut tab).await, BookCoverage::Full);
}

#[tokio::test]
async fn a_gap_says_how_many_it_lost_and_a_repeated_id_is_not_a_gap() {
    let (hub, mut peer, mut tab) = tab().await;
    say(
        &mut peer,
        &format!(
            r#"{{"type":"tape_backfill","symbol":"BTC","trades":[{}],"complete":true}}"#,
            prints(&[1, 9])
        ),
    )
    .await;
    let _ = next_event(&mut tab.events).await;

    let gap = FeedContinuity {
        gap: Some(FeedGap {
            from_ms: 1,
            to_ms: 9,
        }),
        missing_messages: Some(3),
        non_monotonic: false,
    };
    let repeat = FeedContinuity {
        gap: None,
        missing_messages: Some(0),
        non_monotonic: true,
    };
    say(
        &mut peer,
        r#"{"type":"tape_gap","symbol":"BTC","from_ms":1,"to_ms":9,"missing_messages":3}"#,
    )
    .await;
    say(
        &mut peer,
        r#"{"type":"tape_gap","symbol":"BTC","from_ms":9,"to_ms":9,"non_monotonic":true}"#,
    )
    .await;
    assert_eq!(continuity(&mut tab).await, gap);
    assert_eq!(continuity(&mut tab).await, repeat);

    let mut late = hub.subscribe("BTC", Some(100)).expect("late tab");
    let _ = next_event(&mut late.events).await;
    assert_eq!(continuity(&mut late).await, gap);
    assert_eq!(continuity(&mut late).await, repeat);
}

#[tokio::test]
async fn a_page_cut_by_trade_id_keeps_the_prints_of_the_boundary_millisecond() {
    let (_hub, mut peer, mut tab) = tab().await;
    let by_id = r#","by_trade_id":true"#;
    assert_eq!(
        page(&mut peer, &mut tab, &[90, 100, 100, 110], by_id).await,
        [90, 100, 100]
    );
}

#[tokio::test]
async fn a_candle_answer_can_say_it_is_short() {
    let (_hub, mut peer, mut tab) = tab().await;
    assert_eq!(
        candles(&mut peer, &mut tab, r#","incomplete":true"#).await,
        OhlcvSlice::Last { complete: false }
    );
}

#[tokio::test]
async fn the_days_open_is_the_daily_reference_even_beside_a_previous_close() {
    let (_hub, mut peer, mut tab) = tab().await;
    let at = DAY + 5;
    say(
        &mut peer,
        &format!(r#"{{"type":"quote_reference","symbol":"BTC","timestamp_ms":{at},"prev_close":"7","day_open":"8"}}"#),
    )
    .await;
    assert_eq!(
        day_reference(&mut tab).await,
        Some(DayReference::daily_open(DAY, Decimal::new(8, 0)))
    );
}

#[tokio::test]
async fn a_venue_that_keeps_nothing_older_withdraws_paging_and_says_why() {
    let (_hub, mut peer, mut tab) = tab().await;
    say(
        &mut peer,
        r#"{"type":"symbol_capabilities","symbol":"BTC","capabilities":{"history_paging":true,"history_retention_reached":true}}"#,
    )
    .await;
    let caps = *timeout(
        Duration::from_secs(2),
        tab.capabilities
            .wait_for(|caps| caps.history_boundary.is_some()),
    )
    .await
    .expect("in time")
    .expect("open");
    assert!(!caps.history_paging);
    assert_eq!(caps.history_boundary, Some(HistoryBoundary::VenueRetention));
}

#[tokio::test]
async fn a_lost_book_is_not_live_until_a_whole_one_arrives() {
    let (_hub, mut peer, mut tab) = tab().await;
    enable_book(&mut peer, &tab).await;
    let _ = next_status(&mut tab).await; // Connecting

    let windowed = format!(r#"{BOOK},"coverage":{{"window":20}}}}"#);
    say(&mut peer, &windowed).await;
    let window = BookCoverage::Window {
        levels_per_side: 20,
    };
    assert_eq!(next_coverage(&mut tab).await, window);
    let _ = next_status(&mut tab).await; // Synchronized

    for (line, down) in [
        (
            r#"{"type":"book_down","symbol":"BTC","resyncing":true}"#,
            DepthStatus::Resyncing {
                reason: DepthResyncReason::SourceRestarted {
                    cause: "plugin_venue_resync",
                },
            },
        ),
        (
            r#"{"type":"book_down","symbol":"BTC"}"#,
            DepthStatus::Disconnected {
                error_class: "plugin_venue",
            },
        ),
    ] {
        say(&mut peer, line).await;
        assert_eq!(next_status(&mut tab).await, down);
    }

    // A delta has no book to apply to; the next whole one brings it back.
    say(
        &mut peer,
        r#"{"type":"book_delta","symbol":"BTC","timestamp_ms":6,"bids":[],"asks":[]}"#,
    )
    .await;
    say(&mut peer, &windowed).await;
    let next = next_book_event(&mut tab.book_events).await;
    assert!(matches!(next, DepthEvent::Snapshot { generation: 2, .. }));
}

#[tokio::test]
async fn a_tab_that_joins_gets_the_references_of_the_day_the_tape_is_in() {
    let (hub, mut peer, mut tab) = tab().await;
    let quote = format!(
        r#"{{"type":"quote_reference","symbol":"BTC","timestamp_ms":{DAY},"day_open":"8","tick_size":"0.01000000"}}"#
    );
    say(&mut peer, &quote).await;
    let open = Some(DayReference::daily_open(DAY, Decimal::new(8, 0)));
    assert_eq!(day_reference_after_decimals(&mut tab).await, open);

    let mut late = hub.subscribe("BTC", Some(100)).expect("late tab");
    assert_eq!(day_reference_after_decimals(&mut late).await, open);

    // The tape moves into the next day: only the decimals still hold.
    peer.send_raw(
        format!(
            r#"{{"type":"trades_batch","symbol":"BTC","trades":[{}]}}"#,
            prints(&[2 * DAY])
        )
        .as_bytes(),
    )
    .await;
    let _ = next_event(&mut tab.events).await;
    let mut later = hub.subscribe("BTC", Some(100)).expect("next day's tab");
    let decimals = next_event(&mut later.events).await;
    assert!(matches!(decimals, FeedEvent::PriceDecimals(2)));
    assert!(later.events.try_recv().is_err());
}

async fn day_reference_after_decimals(tab: &mut PluginSubscription) -> Option<DayReference> {
    let decimals = next_event(&mut tab.events).await;
    assert!(matches!(decimals, FeedEvent::PriceDecimals(2)));
    day_reference(tab).await
}
