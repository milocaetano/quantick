use super::*;
use crate::Model as _;
use quantick_stores::script_library::ScriptOrigin;
fn fixture() -> State {
    let mut state = State::default();
    Model::update(
        &mut state,
        Intent::Refresh {
            target: (9, 3),
            scripts: vec![ScriptEntry {
                name: "ema.js".into(),
                origin: ScriptOrigin::Embedded(""),
            }],
            active: vec![ActiveEntry {
                slot: 17,
                label: "EMA".into(),
                hidden: false,
                errored: true,
                stale: false,
            }],
        },
    );
    Model::update(&mut state, Intent::Open((9, 3)));
    state
}
#[test]
fn migration_preserves_state_and_effects() {
    for (action, remains_open) in [
        (ActiveAction::ToggleHidden, true),
        (ActiveAction::Settings, false),
        (ActiveAction::Remove, false),
    ] {
        let mut state = fixture();
        Model::update(&mut state, Intent::Query("ema".into()));
        Model::update(&mut state, Intent::Category(Category::Active));
        assert_eq!(
            Model::update(&mut state, Intent::ActiveAction(17, action)),
            vec![Effect::Active(17, action)]
        );
        assert_eq!(state.picker.target.is_some(), remains_open);
    }
    for choice in [Choice::Native("native.ema"), Choice::Script(0)] {
        let mut state = fixture();
        assert_eq!(
            Model::update(&mut state, Intent::SelectEntry(choice.clone())),
            vec![Effect::Add(choice)]
        );
        assert!(state.picker.target.is_none());
        assert!(!state.focus_requested);
    }
    let mut state = fixture();
    assert_eq!(
        Model::update(&mut state, Intent::ViewSource(0)),
        vec![Effect::ViewSource("ema.js".into())]
    );
    assert!(state.picker.target.is_none());
}
/// Enter adds the selected row, Ctrl+Enter opens its source without adding,
/// and a row with no source ignores Ctrl+Enter.
#[test]
fn keyboard_selection_adds_or_opens_only_the_selected_row() {
    let row = |state: &State, choice: &Choice| {
        (state
            .entries
            .iter()
            .position(|entry| &entry.choice == choice))
        .expect("row listed") as isize
    };
    let native = fixture().entries[0].choice.clone();
    assert!(matches!(native, Choice::Native(_)));
    for (case, choice, intent, effects, open) in [
        (
            "enter on a native",
            native.clone(),
            Intent::AddSelected,
            vec![Effect::Add(native.clone())],
            false,
        ),
        (
            "enter on a script",
            Choice::Script(0),
            Intent::AddSelected,
            vec![Effect::Add(Choice::Script(0))],
            false,
        ),
        (
            "ctrl+enter on a script",
            Choice::Script(0),
            Intent::EditSelected,
            vec![Effect::ViewSource("ema.js".into())],
            false,
        ),
        (
            "ctrl+enter on a native",
            native.clone(),
            Intent::EditSelected,
            vec![],
            true,
        ),
    ] {
        let mut state = fixture();
        let step = row(&state, &choice);
        Model::update(&mut state, Intent::MoveSelection(step));
        assert_eq!(Model::update(&mut state, intent), effects, "{case}");
        assert_eq!(state.picker.target.is_some(), open, "{case}");
    }
}
#[test]
fn selection_stays_on_the_list_and_restarts_with_a_new_search() {
    let mut state = fixture();
    let last = state.entries.len() - 1;
    Model::update(&mut state, Intent::MoveSelection(-3));
    assert_eq!(state.selected, 0);
    Model::update(&mut state, Intent::MoveSelection(isize::MAX));
    assert_eq!(state.selected, last);
    Model::update(&mut state, Intent::Query("e".into()));
    assert_eq!(state.selected, 0);
    Model::update(&mut state, Intent::Query("absent".into()));
    assert!(Model::update(&mut state, Intent::MoveSelection(1)).is_empty());
    assert!(Model::update(&mut state, Intent::AddSelected).is_empty());
    assert!(state.picker.target.is_some());
}
/// A refresh that only moves an on-chart status, or relists the library,
/// leaves Enter on the row the trader arrowed to.
#[test]
fn selection_survives_a_refresh_under_an_open_picker() {
    let script = |name: &str| ScriptEntry {
        name: name.into(),
        origin: ScriptOrigin::Embedded(""),
    };
    let mut state = fixture();
    Model::update(&mut state, Intent::MoveSelection(isize::MAX));
    let last = state.selected;
    for (case, scripts, errored, row) in [
        ("chart status", vec![script("ema.js")], false, last),
        (
            "script listed above",
            vec![script("aaa.js"), script("ema.js")],
            false,
            last + 1,
        ),
        ("selected script gone", vec![script("aaa.js")], false, 0),
    ] {
        let mut active = state.indicators.clone();
        active[0].errored = errored;
        let refresh = Intent::Refresh {
            target: (9, 3),
            scripts,
            active,
        };
        Model::update(&mut state, refresh);
        assert_eq!(state.selected, row, "{case}");
    }
}
#[test]
fn control_search_uses_the_same_picker_and_filename_identity() {
    let mut state = fixture();
    let scripts = state.scripts.clone();
    let search = Request::Search {
        query: "eMa".into(),
        category: Category::All,
    };
    let (picker, entries) = Model::control(&mut state, (9, 3), &scripts, search);
    assert_eq!(picker.query, "eMa");
    assert!(entries.iter().any(
        |entry| entry.choice == Choice::Script(0) && entry.name == "Exponential Moving Average"
    ));
    assert_eq!(
        entries
            .iter()
            .map(|entry| entry.choice.clone())
            .collect::<Vec<_>>(),
        vec![Choice::Native("native.ema"), Choice::Script(0)]
    );
}
#[test]
fn unchanged_refresh_keeps_projection_and_focus_is_consumed_once() {
    let mut state = fixture();
    assert!(state.focus_requested);
    Model::update(&mut state, Intent::FocusHandled);
    let entries = state.entries.as_ptr();
    let active = state.active.as_ptr();
    let scripts = state.scripts.clone();
    let indicators = state.indicators.clone();
    Model::update(
        &mut state,
        Intent::Refresh {
            target: (9, 3),
            scripts,
            active: indicators,
        },
    );
    Model::update(&mut state, Intent::Open((9, 3)));
    assert_eq!(state.entries.as_ptr(), entries);
    assert_eq!(state.active.as_ptr(), active);
    assert!(!state.focus_requested);
    Model::update(
        &mut state,
        Intent::Refresh {
            target: (9, 4),
            scripts: vec![],
            active: vec![],
        },
    );
    assert!(state.picker.target.is_none());
    assert!(
        Model::update(
            &mut state,
            Intent::SelectEntry(Choice::Native("native.ema"))
        )
        .is_empty()
    );
}
#[test]
fn stale_or_filtered_actions_have_no_effect() {
    let mut state = fixture();
    Model::update(&mut state, Intent::Query("absent".into()));
    assert!(
        Model::update(
            &mut state,
            Intent::SelectEntry(Choice::Native("native.ema"))
        )
        .is_empty()
    );
    assert!(Model::update(&mut state, Intent::ViewSource(0)).is_empty());
    assert!(Model::update(&mut state, Intent::ActiveAction(17, ActiveAction::Remove)).is_empty());
    assert!(state.picker.target.is_some());
    assert!(Model::update(&mut state, Intent::Close).is_empty());
    assert!(state.picker.target.is_none());
}

#[test]
fn active_status_preserves_error_stale_hidden_precedence() {
    let mut entry = fixture().active.remove(0);
    entry.hidden = true;
    entry.stale = true;
    assert_eq!(entry.status(), Status::Errored);
    entry.errored = false;
    assert_eq!(entry.status(), Status::Stale);
    entry.stale = false;
    assert_eq!(entry.status(), Status::Hidden);
    entry.hidden = false;
    assert_eq!(entry.status(), Status::Running);
}
