//! Prints a plugin recovered after losing its venue reach the chart as history.

use super::*;

fn prints(at: &[i64]) -> Vec<PluginTradeWire> {
    at.iter()
        .map(|&timestamp_ms| PluginTradeWire {
            timestamp_ms,
            price: Decimal::ONE,
            quantity: Decimal::ONE,
            side: PluginTradeSide::Buy,
            trade_id: None,
            deal_count: None,
        })
        .collect()
}

/// What an event is to the chart, and the times of its prints.
fn heard(event: &FeedEvent) -> (&'static str, Vec<i64>) {
    let (kind, trades) = match event {
        FeedEvent::Backfilled(trades) => ("opening", trades.as_slice()),
        FeedEvent::Refilled(trades) => ("refill", trades.as_slice()),
        FeedEvent::Live(trade) => ("live", std::slice::from_ref(trade)),
        FeedEvent::LiveBatch(trades) => ("live", trades.as_slice()),
        _ => panic!("no print"),
    };
    (
        kind,
        trades.iter().map(|trade| trade.timestamp_ms).collect(),
    )
}

#[tokio::test]
async fn recovered_prints_are_history_and_the_prints_after_them_live() {
    for (case, backfill, expected) in [
        ("after an opening", &[1_000_i64][..], "refill"),
        ("before any print", &[][..], "opening"),
    ] {
        let (hub, mut peer) =
            start_authenticated_hub("any-venue", PluginCapabilitiesWire::default()).await;
        let mut tab = hub.subscribe("WINZ26", None).expect("tab");
        let _ = peer.recv().await;
        let symbol = || "WINZ26".to_string();
        peer.send(&PluginToHostMsg::TapeBackfill {
            symbol: symbol(),
            trades: prints(backfill),
            complete: true,
        })
        .await;
        peer.send(&PluginToHostMsg::RecoveredTrades {
            symbol: symbol(),
            trades: prints(&[2_000, 2_001]),
        })
        .await;
        peer.trade(3_000).await;

        let opening = heard(&next_event(&mut tab.events).await);
        assert_eq!(opening, ("opening", backfill.to_vec()), "{case}");
        let recovered = heard(&next_event(&mut tab.events).await);
        assert_eq!(recovered, (expected, vec![2_000, 2_001]), "{case}");
        let live = heard(&next_event(&mut tab.events).await);
        assert_eq!(live, ("live", vec![3_000]), "{case}");

        // A tab that joins later gets every print once, all of it history.
        let mut late = hub.subscribe("WINZ26", None).expect("late tab");
        let (kind, times) = heard(&next_event(&mut late.events).await);
        let mut all = backfill.to_vec();
        all.extend([2_000, 2_001, 3_000]);
        assert_eq!((kind, times), ("opening", all), "{case}");
    }
}
