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

/// The unwatched positions keep their own place behind the lock's popup. A
/// dismissed position stays quiet however often it leaves and returns; a new
/// one is shown.
#[test]
fn an_unwatched_position_is_shown_until_it_is_dismissed_or_watched_again() {
    let mut state = State::default();
    let shown = |state: &State| state.pending().map(|popup| popup.message.clone());
    let left = |message: &str, positions: &[&str]| {
        Intent::held(HeldNotice {
            title: "Lock".into(),
            message: message.into(),
            kind: HeldKind::Unwatched {
                positions: positions.iter().map(|key| (*key).to_owned()).collect(),
            },
        })
    };
    Model::update(&mut state, left("WIN", &["win"]));
    Model::update(
        &mut state,
        Intent::lock("Lock".into(), "refused".into(), false),
    );
    assert_eq!(shown(&state).as_deref(), Some("refused"), "never replaced");
    Model::update(&mut state, Intent::Dismiss);
    assert_eq!(shown(&state).as_deref(), Some("WIN"), "nor lost behind it");
    Model::update(&mut state, left("", &[]));
    assert_eq!(shown(&state), None, "watched again");
    Model::update(&mut state, left("WIN", &["win"]));
    assert_eq!(shown(&state).as_deref(), Some("WIN"), "not dismissed yet");
    Model::update(&mut state, Intent::Dismiss);
    for _ in 0..3 {
        Model::update(&mut state, left("", &[]));
        Model::update(&mut state, left("WIN", &["win"]));
        assert_eq!(shown(&state), None, "dismissed");
    }
    Model::update(&mut state, left("both", &["win", "wdo"]));
    assert_eq!(shown(&state).as_deref(), Some("both"), "a new position");
}
