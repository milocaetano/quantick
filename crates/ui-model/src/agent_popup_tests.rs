use super::*;
use crate::Model as _;

fn popup(message: &str) -> AgentPopup {
    AgentPopup {
        title: "Assistant".to_string(),
        message: message.to_string(),
        author: "tester".to_string(),
    }
}

/// The surface starts empty, so an application that never hears from the
/// assistant paints no window.
#[test]
fn a_new_surface_has_nothing_to_show() {
    assert!(State::default().pending().is_none());
}

/// Last message wins, rather than queueing behind one the trader has not
/// dismissed.
#[test]
fn a_second_popup_replaces_the_first() {
    let mut surface = State::default();
    Model::update(&mut surface, Intent::Show(popup("first")));
    Model::update(&mut surface, Intent::Show(popup("second")));
    assert_eq!(
        surface.pending().map(|p| p.message.as_str()),
        Some("second")
    );
}
#[test]
fn migration_preserves_state_and_effects() {
    let mut state = State::default();
    for close in [Intent::Dismiss, Intent::WindowClosed] {
        Model::update(&mut state, Intent::Show(popup("first")));
        Model::update(&mut state, Intent::Show(popup("latest")));
        assert_eq!(state.pending().unwrap().message, "latest");
        assert_eq!(
            (Model::update(&mut state, close), state.pending()),
            ((), None)
        );
        Model::update(&mut state, Intent::Dismiss);
        assert!(state.pending().is_none());
    }
}

/// The lock's popup stays in front whatever is shown after it, a newer one
/// updates it, and dismissing it uncovers what waited behind.
#[test]
fn a_held_popup_is_covered_only_by_a_newer_one() {
    let mut state = State::default();
    let shown = |state: &State| state.pending().map(|popup| popup.message.clone());
    Model::update(
        &mut state,
        Intent::lock("Lock".into(), "first".into(), false),
    );
    Model::update(&mut state, Intent::alert("Price".into(), "alert".into()));
    assert_eq!(shown(&state).as_deref(), Some("first"));
    Model::update(
        &mut state,
        Intent::lock("Lock".into(), "second".into(), true),
    );
    assert_eq!(shown(&state).as_deref(), Some("second"), "updated");
    Model::update(&mut state, Intent::Dismiss);
    assert_eq!(shown(&state).as_deref(), Some("alert"), "one, not stacked");
    Model::update(&mut state, Intent::WindowClosed);
    assert_eq!(shown(&state), None);
    Model::update(&mut state, Intent::lock("Lock".into(), "late".into(), true));
    assert_eq!(shown(&state), None, "an update raises nothing");
}
