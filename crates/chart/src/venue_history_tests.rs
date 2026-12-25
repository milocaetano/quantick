use super::*;
use quantick_engine::test_support::flat_bar;
fn bar(ms: i64) -> Bar {
    flat_bar(ms, ms + 1)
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
