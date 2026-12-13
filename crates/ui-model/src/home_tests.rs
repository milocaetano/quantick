use super::*;
use crate::Model as _;

#[test]
fn migration_preserves_state_and_effects() {
    let mut state = State;
    // Opening the picker does not leave Home or mutate market identity.
    // Closing it and asking again remains available without a reset.
    for _ in 0..2 {
        assert_eq!(
            Model::update(&mut state, Intent::OpenMarket),
            Effects::OpenMarket
        );
        assert_eq!(state, State);
    }
}
