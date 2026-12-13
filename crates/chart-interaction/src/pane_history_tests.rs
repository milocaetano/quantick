use super::*;
#[test]
fn empty_and_repeated_resets_preserve_the_first_anchor_basis() {
    let mut state = HistoryState::default();
    state.defer_reanchor(100);
    state.defer_reanchor(0);
    assert_eq!(state.settle_reanchor(0), None);
    assert_eq!(state.settle_reanchor(20), Some(100));
    assert_eq!(state.settle_reanchor(20), None);
}
#[test]
fn settled_prefix_and_lead_changes_distinguish_rebuild_from_signed_anchor_shift() {
    let mut state = HistoryState::default();
    let old = PrefixIdentity {
        count: 10,
        first: Some(0),
        last: Some(9),
    };
    assert_eq!(
        state.prefix_change(old, old, false),
        PrefixChange::Unchanged
    );
    assert_eq!(state.revision(), 0);
    assert_eq!(state.prefix_change(old, old, true), PrefixChange::LeadOnly);
    let shorter = PrefixIdentity {
        count: 4,
        first: Some(0),
        last: Some(9),
    };
    assert_eq!(
        state.prefix_change(old, shorter, false),
        PrefixChange::Replace { delta: -6 }
    );
    assert_eq!(state.revision(), 2);
    let shifted = PrefixIdentity {
        first: Some(-10),
        ..old
    };
    assert_eq!(
        state.prefix_change(old, shifted, false),
        PrefixChange::Replace { delta: 0 }
    );
    assert_eq!(state.revision(), 3);
}
