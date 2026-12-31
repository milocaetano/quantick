use quantick_plugin_protocol::Decimal;

use super::*;
use crate::depth::DepthLevel;

fn level(price: i64, quantity: i64) -> DepthLevel {
    DepthLevel {
        price: Decimal::from(price),
        quantity: Decimal::from(quantity),
    }
}

fn snapshot(last_update_id: u64) -> DepthSnapshot {
    DepthSnapshot {
        last_update_id,
        bids: vec![level(99, 5)],
        asks: vec![level(101, 7)],
    }
}

fn update(first: u64, final_id: u64, bids: Vec<DepthLevel>) -> DepthUpdate {
    DepthUpdate {
        event_time_ms: 1_000,
        symbol: "BTCUSDT".to_string(),
        first_update_id: first,
        final_update_id: final_id,
        previous_update_id: None,
        bids,
        asks: Vec::new(),
    }
}

#[test]
fn snapshot_waits_for_a_bridging_update() {
    let mut sync = DepthSynchronizer::new("btcusdt", 7);
    let installed = sync.install_snapshot(&snapshot(100), 5_000).unwrap();
    assert_eq!(installed.snapshot_update_id, 100);
    assert_eq!(
        sync.phase(),
        SyncPhase::AwaitingBridge {
            snapshot_update_id: 100
        }
    );

    let outcome = sync.apply(&update(99, 101, vec![level(99, 4)])).unwrap();
    assert!(matches!(
        outcome,
        SyncApplyOutcome::Applied {
            bridged_snapshot: true,
            final_update_id: 101,
            ..
        }
    ));
    assert_eq!(
        sync.phase(),
        SyncPhase::Synchronized {
            current_update_id: 101
        }
    );
}

#[test]
fn stale_event_is_ignored_without_mutation() {
    let mut sync = DepthSynchronizer::new("BTCUSDT", 1);
    sync.install_snapshot(&snapshot(100), 100).unwrap();
    let outcome = sync.apply(&update(90, 100, vec![level(99, 999)])).unwrap();
    assert_eq!(
        outcome,
        SyncApplyOutcome::Stale {
            final_update_id: 100,
            current_update_id: 100
        }
    );
    assert_eq!(sync.book().best_bid().unwrap().quantity, Decimal::from(5));
}

#[test]
fn gap_is_typed_and_does_not_advance_the_book() {
    let mut sync = DepthSynchronizer::new("BTCUSDT", 1);
    sync.install_snapshot(&snapshot(100), 100).unwrap();
    let error = sync
        .apply(&update(102, 103, vec![level(99, 1)]))
        .unwrap_err();
    assert_eq!(
        error,
        DepthApplyError::Gap {
            current_update_id: 100,
            expected_update_id: 101,
            got_first_update_id: 102,
            got_final_update_id: 103
        }
    );
    assert_eq!(sync.book().last_update_id(), Some(100));
    assert_eq!(sync.book().best_bid().unwrap().quantity, Decimal::from(5));
}

#[test]
fn zero_quantity_removes_a_level() {
    let mut sync = DepthSynchronizer::new("BTCUSDT", 1);
    sync.install_snapshot(&snapshot(100), 100).unwrap();
    sync.apply(&update(101, 101, vec![level(99, 0)])).unwrap();
    assert_eq!(sync.book().bid_count(), 0);
}

#[test]
fn different_symbol_is_rejected() {
    let mut sync = DepthSynchronizer::new("BTCUSDT", 1);
    sync.install_snapshot(&snapshot(100), 100).unwrap();
    let mut wrong = update(101, 101, Vec::new());
    wrong.symbol = "ETHUSDT".to_string();
    assert!(matches!(
        sync.apply(&wrong),
        Err(DepthApplyError::SymbolMismatch { .. })
    ));
}
