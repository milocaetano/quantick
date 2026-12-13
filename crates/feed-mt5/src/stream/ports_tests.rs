use super::*;

/// Poisons the pager's lock the way a real panic would: a thread holding
/// it unwinds.
fn poisoned_pager() -> HistoryPager {
    let pager = HistoryPager::new();
    let holder = pager.clone();
    let joined = std::thread::spawn(move || {
        let _held = holder.0.request.lock();
        panic!("panic while holding the history pager lock");
    })
    .join();
    assert!(joined.is_err(), "the holding thread must have panicked");
    assert!(pager.0.request.is_poisoned(), "the lock must be poisoned");
    pager
}

#[tokio::test]
async fn a_poisoned_lock_still_serves_the_whole_request_cycle() {
    let pager = poisoned_pager();

    assert!(pager.request(500, 1_000), "first click is accepted");
    assert!(
        !pager.request(500, 900),
        "second click is dropped while queued"
    );
    assert_eq!(pager.take_request().await, (500, 1_000));
    assert!(pager.is_in_flight(), "taking the request raises the gate");
    assert!(pager.settle_owed(), "the taken request was owed a reply");
    assert!(!pager.is_in_flight(), "settling lowers the gate");

    assert!(pager.request(250, 800), "the next click is heard");
    assert!(pager.abandon(), "a queued request is owed on abandon");
    assert!(!pager.abandon(), "abandon clears what it reported");
}
