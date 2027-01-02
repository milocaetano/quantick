//! The port's pulls answer what the channels hold, and a closed channel is
//! told apart from a quiet one.

use super::*;
use crate::FeedHandle;

/// A port over channels the test holds the senders of.
fn port() -> (
    FeedPort,
    mpsc::Sender<FeedEvent>,
    mpsc::Sender<FeedNotice>,
    mpsc::Receiver<FeedCommand>,
) {
    let (events, event_rx) = mpsc::channel(4);
    let (notices, notice_rx) = mpsc::channel(4);
    let (command_tx, commands) = mpsc::channel(1);
    let handle = FeedHandle {
        events: event_rx,
        book_events: mpsc::channel(1).1,
        notices: notice_rx,
        capabilities: crate::fixed_capabilities(FeedCapabilities::none()),
        latency: crate::unsplit_latency(),
        commands: command_tx,
        replay: None,
    };
    let (port, recording) = FeedPort::open(handle);
    assert!(recording.is_none(), "a live feed plays nothing");
    (port, events, notices, commands)
}

/// What was queued before the end still arrives; then the closed channel
/// says so, every time it is pulled.
#[test]
fn a_closed_event_channel_pulls_what_was_queued_then_closed() {
    let (mut port, events, _notices, _commands) = port();
    assert!(matches!(port.next_event(), Pull::Empty), "a quiet feed");
    events
        .try_send(FeedEvent::Reset)
        .expect("room on the channel");
    drop(events);
    assert!(matches!(port.next_event(), Pull::Item(FeedEvent::Reset)));
    assert!(matches!(port.next_event(), Pull::Closed));
    assert!(matches!(port.next_event(), Pull::Closed));
}

/// Binance and replay hand over a closed notice channel: pulling it yields
/// nothing, not an error the caller special-cases.
#[test]
fn a_closed_notice_channel_pulls_nothing() {
    let (mut port, _events, notices, _commands) = port();
    notices
        .try_send(FeedNotice::Connected)
        .expect("room on the channel");
    drop(notices);
    assert_eq!(port.next_notice(), Some(FeedNotice::Connected));
    assert_eq!(port.next_notice(), None);
}

/// A request is queued, a full channel is busy, a dropped feed is gone.
#[test]
fn a_request_says_what_the_command_channel_did() {
    let (mut port, _events, _notices, commands) = port();
    let ask =
        LinkRequest::Feed(quantick_sources::link_request::FeedRequest::OlderTrades { count: 1 });
    assert_eq!(port.request(ask), Delivery::Sent);
    assert_eq!(port.request(ask), Delivery::Busy);
    drop(commands);
    assert_eq!(port.request(ask), Delivery::Gone);
}

/// A writer that falls behind costs a marked hole, never a silent one.
#[test]
fn a_full_recording_queue_marks_a_hole_without_waiting() {
    let (queue, passed) = sync_channel(2);
    let mut tap = Tap {
        queue: Some(queue),
        status: Arc::default(),
        delivered: 0,
        behind: false,
        resync: false,
        writer: None,
    };
    for _ in 0..3 {
        tap.send(Passed::Trades(Vec::new()));
    }
    assert!(matches!(passed.try_recv(), Ok(Passed::Trades(_))));
    assert!(matches!(passed.try_recv(), Ok(Passed::Trades(_))));
    tap.send(Passed::Trades(Vec::new()));
    assert!(matches!(passed.try_recv(), Ok(Passed::Hole)));
    assert!(matches!(passed.try_recv(), Ok(Passed::Trades(_))));
}
