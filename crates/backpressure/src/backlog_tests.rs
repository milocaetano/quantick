use super::*;
use std::sync::mpsc::sync_channel;

/// Equal parities fold; the survivor sums, so a test can tell one merge
/// from none.
fn sum_equal_parity(older: &mut u64, newer: u64) -> Option<u64> {
    if *older % 2 == newer % 2 {
        *older += newer;
        None
    } else {
        Some(newer)
    }
}

#[test]
fn a_full_queue_parks_in_order_and_drains_oldest_first() {
    let (tx, rx) = sync_channel(2);
    let mut parked = Parked::new(never);
    assert_eq!(parked.offer(&tx, 1).unwrap(), (Admitted::Queued, 0));
    assert_eq!(parked.offer(&tx, 2).unwrap(), (Admitted::Queued, 0));
    assert_eq!(parked.offer(&tx, 3).unwrap(), (Admitted::Parked, 0));
    assert_eq!(parked.offer(&tx, 4).unwrap(), (Admitted::Parked, 0));
    assert_eq!(parked.len(), 2);
    assert_eq!(rx.try_recv(), Ok(1));
    // One slot freed: the oldest parked command takes it, the new one
    // still waits behind the other.
    assert_eq!(parked.offer(&tx, 5).unwrap(), (Admitted::Parked, 1));
    assert_eq!(parked.len(), 2);
    assert_eq!(rx.try_recv(), Ok(2));
    assert_eq!(rx.try_recv(), Ok(3));
    assert_eq!(parked.drain(&tx).unwrap(), 2);
    assert_eq!(parked.len(), 0);
    assert_eq!(rx.try_iter().collect::<Vec<_>>(), vec![4, 5]);
}

#[test]
fn a_superseding_command_folds_into_the_last_parked_one_only() {
    let (tx, rx) = sync_channel(1);
    let mut parked = Parked::new(sum_equal_parity);
    assert_eq!(parked.offer(&tx, 1).unwrap().0, Admitted::Queued);
    assert_eq!(parked.offer(&tx, 2).unwrap().0, Admitted::Parked);
    assert_eq!(parked.offer(&tx, 4).unwrap().0, Admitted::Merged);
    // Odd after even: no fold, and no reaching past the back for a
    // partner — order is the point.
    assert_eq!(parked.offer(&tx, 3).unwrap().0, Admitted::Parked);
    assert_eq!(parked.offer(&tx, 8).unwrap().0, Admitted::Parked);
    assert_eq!(parked.len(), 3);
    assert_eq!(rx.try_recv(), Ok(1));
    assert_eq!(parked.drain(&tx).unwrap(), 1);
    assert_eq!(rx.try_recv(), Ok(6));
    assert_eq!(parked.drain(&tx).unwrap(), 1);
    assert_eq!(rx.try_recv(), Ok(3));
    assert_eq!(parked.drain(&tx).unwrap(), 1);
    assert_eq!(rx.try_recv(), Ok(8));
    assert_eq!(parked.len(), 0);
}

#[test]
fn a_gone_worker_returns_the_command_and_counts_the_parked_ones_lost() {
    let (tx, rx) = sync_channel(1);
    let mut parked = Parked::new(never);
    assert_eq!(parked.offer(&tx, 1).unwrap().0, Admitted::Queued);
    assert_eq!(parked.offer(&tx, 2).unwrap().0, Admitted::Parked);
    assert_eq!(parked.offer(&tx, 3).unwrap().0, Admitted::Parked);
    drop(rx);
    assert_eq!(
        parked.offer(&tx, 4),
        Err(Refused {
            command: 4,
            lost: 2,
            sent: 0
        })
    );
    assert_eq!(parked.len(), 0);
    assert_eq!(
        parked.offer(&tx, 5),
        Err(Refused {
            command: 5,
            lost: 0,
            sent: 0
        })
    );
    assert_eq!(parked.drain(&tx), Ok(0));
}
