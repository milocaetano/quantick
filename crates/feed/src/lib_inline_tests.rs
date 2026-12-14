use super::*;

#[test]
fn a_provider_that_cannot_split_publishes_nothing_forever() {
    // The other half of the port, exercised by a second implementation:
    // three of the four providers in this repo publish exactly this, and a
    // receiver whose sender is already gone has to keep answering `None`
    // rather than closing or panicking on the frame that reads it.
    let unsplit = unsplit_latency();
    assert_eq!(*unsplit.borrow(), None);
    assert_eq!(*unsplit.borrow(), None, "and on every frame after");
}

#[test]
fn a_provider_that_can_split_publishes_its_newest_reading() {
    // A `watch`, not a queue: a consumer that missed three samples must
    // read the newest one, never a backlog of readings that are no longer
    // true. This is the behaviour the status bar and the health view both
    // depend on, and the reason the port is a watch at all.
    let (tx, rx) = watch::channel::<Option<FeedLatency>>(None);
    let reading = |ms: i64| FeedLatency {
        arrival_lag_ms: ms,
        source_lag_ms: Some(ms - 100),
        source_lag_peak_ms: Some(ms - 100),
        transport_lag_ms: Some(100),
        hop: Some("bridge"),
        prints: 64,
    };
    tx.send_replace(Some(reading(9_000)));
    tx.send_replace(Some(reading(300)));
    assert_eq!(
        rx.borrow().map(|split| split.arrival_lag_ms),
        Some(300),
        "the newest reading, not the first"
    );

    // A feed that stops leaves its last reading standing rather than
    // closing the channel out from under a frame that is mid-draw.
    drop(tx);
    assert_eq!(rx.borrow().map(|split| split.arrival_lag_ms), Some(300));
}

#[test]
fn reconnect_loop_lifecycle_uses_explicit_transport_notices() {
    let mut ever_connected = false;

    assert!(matches!(
        connection_notice(false, &mut ever_connected, "Binance"),
        FeedNotice::Working { headline } if headline == "connecting to Binance"
    ));
    assert_eq!(
        connection_notice(true, &mut ever_connected, "Binance"),
        FeedNotice::Connected
    );
    assert!(matches!(
        connection_notice(false, &mut ever_connected, "Binance"),
        FeedNotice::Reconnecting { headline }
            if headline == "Binance disconnected — reconnecting"
    ));
}
