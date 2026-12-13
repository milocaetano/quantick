use super::*;
fn bar(ms: i64) -> Bar {
    Bar {
        open_time: ms,
        close_time: ms + 1,
        open: 1.into(),
        high: 1.into(),
        low: 1.into(),
        close: 1.into(),
        buy_volume: 1.into(),
        sell_volume: 0.into(),
        trade_count: 1,
    }
}
#[test]
fn admission_owns_storage_and_preserves_lead_only_prefix() {
    let mut venue = VenueHistory::default();
    let mut history = HistoryState::default();
    assert_eq!(
        venue.install(vec![bar(1), bar(2)], &mut history, false),
        PrefixChange::Replace { delta: 2 }
    );
    assert_eq!(venue.len(), 2);
    assert_eq!(history.revision(), 1);
    assert_eq!(
        venue.install(vec![bar(1), bar(2)], &mut history, false),
        PrefixChange::Unchanged
    );
    assert_eq!(history.revision(), 1);
    assert_eq!(
        venue.install(vec![bar(1), bar(2)], &mut history, true),
        PrefixChange::LeadOnly
    );
    assert_eq!(venue[0].open_time, 1);
    assert_eq!(
        venue.install(vec![bar(2)], &mut history, false),
        PrefixChange::Replace { delta: -1 }
    );
    assert_eq!(venue.len(), 1);
    assert_eq!(venue[0].open_time, 2);
}
