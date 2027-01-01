//! `list_symbols` over a session, and the end of one a search alone started.

use quantick_feed_plugin::{PluginSymbolInfoWire, SymbolsRefused};

use super::*;

/// A hub and its fake plugin, and the search just sent to it.
async fn searching() -> (
    PluginSessionHub,
    FakePluginPeer,
    u64,
    tokio::sync::oneshot::Receiver<quantick_feed_plugin::SymbolsAnswer>,
) {
    let (hub, mut peer) =
        start_authenticated_hub("searched", PluginCapabilitiesWire::default()).await;
    let answer = hub.list_symbols("so").expect("the session is open");
    let request_id = match peer.recv().await {
        HostToPluginMsg::ListSymbols { request_id, query } => {
            assert_eq!(query.as_deref(), Some("so"));
            request_id
        }
        other => panic!("expected list_symbols, got {other:?}"),
    };
    (hub, peer, request_id, answer)
}

#[tokio::test]
async fn a_search_hears_the_answer_the_refusal_or_that_the_session_ended() {
    let listed = vec![PluginSymbolInfoWire {
        symbol: "SOL".to_owned(),
        description: None,
        exchange: None,
        tick_size: None,
    }];
    for error in [None, Some("offline".to_owned())] {
        let (_hub, mut peer, request_id, answer) = searching().await;
        peer.send(&PluginToHostMsg::SymbolsList {
            request_id,
            symbols: listed.clone(),
            error: error.clone(),
        })
        .await;
        let heard = timeout(Duration::from_secs(3), answer).await;
        let heard = heard.expect("answered in time").expect("not dropped");
        match error {
            Some(why) => assert_eq!(heard, Err(SymbolsRefused(why))),
            None => assert_eq!(heard, Ok(listed.clone())),
        }
    }

    let (_hub, peer, _, answer) = searching().await;
    drop(peer);
    let heard = timeout(Duration::from_secs(3), answer).await;
    assert!(heard.expect("told in time").is_err(), "the session ended");
}

#[tokio::test]
async fn a_subscription_before_the_end_keeps_the_session() {
    let (hub, mut peer, ..) = searching().await;
    let _chart = hub.subscribe("SOL", None).expect("the session is open");

    assert!(!hub.end_unless_subscribed().await);

    assert!(!hub.is_closed());
    assert!(matches!(
        peer.recv().await,
        HostToPluginMsg::SubscribeTape { .. }
    ));
    peer.assert_no_msg_within(Duration::from_millis(200)).await;
}

#[tokio::test]
async fn a_session_nothing_subscribed_to_ends_and_takes_no_subscription_after() {
    let (hub, mut peer, ..) = searching().await;

    assert!(hub.end_unless_subscribed().await);

    assert!(matches!(peer.recv().await, HostToPluginMsg::Shutdown));
    assert!(hub.is_closed());
    assert!(hub.subscribe("SOL", None).is_err());
}
