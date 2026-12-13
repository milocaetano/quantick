use super::*;
use crate::Model as _;
#[test]
fn title_buttons_resolve_state_and_hide_disabled_agent_access() {
    let mut state = State::default();
    Model::update(&mut state, Intent::Refresh(Snapshot::default()));
    assert_eq!(
        Model::update(
            &mut state,
            Intent::Actions(vec![Action::ToggleMaximize, Action::Agent, Action::Menu])
        ),
        Effects(vec![Action::Maximize, Action::Menu])
    );
    Model::update(
        &mut state,
        Intent::Refresh(Snapshot {
            maximized: true,
            agent_on: true,
            ..Snapshot::default()
        }),
    );
    assert_eq!(
        Model::update(
            &mut state,
            Intent::Actions(vec![Action::ToggleMaximize, Action::Agent])
        ),
        Effects(vec![Action::Restore, Action::Agent])
    );
}
