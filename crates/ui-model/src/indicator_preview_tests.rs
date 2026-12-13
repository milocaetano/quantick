use super::*;
use crate::Model as _;

#[test]
fn migration_preserves_state_and_effects() {
    for forced in [false, true] {
        for (preview_available, focused_available, expected) in [
            (false, false, Target::None),
            (
                false,
                true,
                if forced {
                    Target::Focused
                } else {
                    Target::None
                },
            ),
            (true, false, Target::Preview),
            (true, true, Target::Preview),
        ] {
            let mut state = State::default();
            Model::update(&mut state, Intent::Force(forced));
            let refresh = || Intent::Refresh {
                preview_available,
                focused_available,
            };
            Model::update(&mut state, refresh());
            assert_eq!(state.target, expected);
            Model::update(&mut state, refresh());
            assert_eq!(state.target, expected);
            Model::update(&mut state, Intent::Force(false));
            assert!(!state.forced);
            assert_eq!(
                state.target,
                if preview_available {
                    Target::Preview
                } else {
                    Target::None
                }
            );
            Model::update(
                &mut state,
                Intent::Refresh {
                    preview_available: false,
                    focused_available: false,
                },
            );
            assert_eq!(state.target, Target::None);
        }
    }
}
