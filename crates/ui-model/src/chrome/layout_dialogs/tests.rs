use super::*;
use crate::Model as _;

fn begin(state: &mut State, tab: u64, pane: PaneSide, layout: LayoutId) {
    assert_eq!(
        Model::update(
            state,
            Intent::BeginRename {
                tab,
                pane,
                layout,
                name: "Original".into(),
            },
        ),
        Effects::None
    );
}

fn finish(escaped: bool, enter: bool, lost_focus: bool) -> Intent {
    Intent::Finish {
        escaped,
        enter,
        lost_focus,
    }
}

#[test]
fn layout_rename_keeps_its_address_and_replaces_only_on_begin() {
    let mut state = State::default();
    begin(&mut state, 7, PaneSide::Time(1), LayoutId(3));
    Model::update(&mut state, Intent::Edit("Changed".into()));
    Model::update(&mut state, finish(false, false, false));
    Model::update(
        &mut state,
        Intent::RequestDelete {
            layout: LayoutId(9),
            exists: true,
        },
    );
    assert_eq!(
        state.rename(),
        Some(&Rename {
            tab: 7,
            pane: PaneSide::Time(1),
            layout: LayoutId(3),
            draft: "Changed".into(),
        })
    );
    begin(&mut state, 8, PaneSide::Flow, LayoutId(4));
    let renamed = state.rename().unwrap();
    assert_eq!(
        (renamed.tab, renamed.pane, renamed.layout),
        (8, PaneSide::Flow, LayoutId(4))
    );
    assert_eq!(renamed.draft, "Original");
    assert_eq!(state.pending_delete(), Some(LayoutId(9)));
}

#[test]
fn layout_rename_escape_wins_and_commit_closes_before_host_result() {
    let mut state = State::default();
    begin(&mut state, 7, PaneSide::Flow, LayoutId(3));
    assert_eq!(
        Model::update(&mut state, finish(true, true, true)),
        Effects::Focus {
            tab: 7,
            pane: PaneSide::Flow
        }
    );
    assert!(state.rename().is_none());
    for (enter, lost_focus, text) in [(true, false, "  "), (false, true, "New name")] {
        begin(&mut state, 7, PaneSide::Flow, LayoutId(3));
        Model::update(&mut state, Intent::Edit(text.into()));
        let effect = Model::update(&mut state, finish(false, enter, lost_focus));
        assert!(
            state.rename().is_none(),
            "host validation or failure cannot leave an editor"
        );
        assert_eq!(
            effect,
            Effects::Rename {
                layout: LayoutId(3),
                name: text.into(),
                target: Some((7, PaneSide::Flow)),
            }
        );
        assert_eq!(
            Model::update(&mut state, finish(false, true, true)),
            Effects::None
        );
    }
}

#[test]
fn layout_delete_consumes_once_and_missing_layout_clears() {
    let mut state = State::default();
    for confirm in [false, true] {
        Model::update(
            &mut state,
            Intent::RequestDelete {
                layout: LayoutId(3),
                exists: true,
            },
        );
        let effect = Model::update(&mut state, Intent::AnswerDelete(confirm));
        assert!(
            state.pending_delete().is_none(),
            "consumed before host deletion, even on failure"
        );
        assert_eq!(
            effect,
            if confirm {
                Effects::Delete(LayoutId(3))
            } else {
                Effects::None
            }
        );
        assert_eq!(
            Model::update(&mut state, Intent::AnswerDelete(true)),
            Effects::None
        );
    }
    Model::update(
        &mut state,
        Intent::RequestDelete {
            layout: LayoutId(3),
            exists: true,
        },
    );
    Model::update(
        &mut state,
        Intent::RequestDelete {
            layout: LayoutId(9),
            exists: false,
        },
    );
    assert_eq!(state.pending_delete(), None);
    assert_eq!(
        Model::update(&mut state, Intent::AnswerDelete(true)),
        Effects::None
    );
}

#[test]
fn layout_reload_clears_both_transient_editors() {
    let mut state = State::default();
    begin(&mut state, 7, PaneSide::Time(0), LayoutId(3));
    Model::update(
        &mut state,
        Intent::RequestDelete {
            layout: LayoutId(9),
            exists: true,
        },
    );
    assert_eq!(Model::update(&mut state, Intent::Reload), Effects::None);
    assert!(state.rename().is_none());
    assert!(state.pending_delete().is_none());
    assert_eq!(
        Model::update(&mut state, finish(false, true, true)),
        Effects::None
    );
    assert_eq!(
        Model::update(&mut state, Intent::AnswerDelete(true)),
        Effects::None
    );
}

#[test]
fn external_commit_needs_no_matching_draft_and_cancel_ignores_delete() {
    let mut state = State::default();
    for active_editor in [false, true] {
        if active_editor {
            begin(&mut state, 7, PaneSide::Flow, LayoutId(3));
        }
        assert_eq!(
            Model::update(
                &mut state,
                Intent::Commit {
                    layout: LayoutId(9),
                    name: "External".into()
                }
            ),
            Effects::Rename {
                layout: LayoutId(9),
                name: "External".into(),
                target: None,
            }
        );
        assert!(state.rename().is_none());
    }
    Model::update(&mut state, Intent::Edit("No editor".into()));
    assert!(state.rename().is_none());
    begin(&mut state, 7, PaneSide::Flow, LayoutId(3));
    Model::update(
        &mut state,
        Intent::RequestDelete {
            layout: LayoutId(9),
            exists: true,
        },
    );
    assert_eq!(
        Model::update(&mut state, Intent::CancelRename),
        Effects::None
    );
    assert!(state.rename().is_none());
    assert_eq!(state.pending_delete(), Some(LayoutId(9)));
}

const PANE: PaneAt = (7, PaneSide::Flow);
const CHART: PixelRect = PixelRect {
    left: 10.0,
    top: 0.0,
    right: 410.0,
    bottom: 300.0,
};
/// On the open strip, off it, and on the time axis under it.
const ON: [f32; 2] = [50.0, 290.0];
const OFF: [f32; 2] = [50.0, 100.0];
const AXIS: [f32; 2] = [50.0, 310.0];
/// The layout button in that axis, and a point on it.
const BUTTON: PixelRect = PixelRect {
    left: 15.0,
    top: 303.0,
    right: 40.0,
    bottom: 321.0,
};
const ON_BUTTON: [f32; 2] = [20.0, 312.0];

/// A frame at `now` with the pointer at `at`, `held` there or not.
fn frame(now: f64, at: [f32; 2], held: bool) -> StripFrame {
    StripFrame {
        now,
        strips: vec![(PANE, strip_rect(CHART, None), LayoutId(1))],
        buttons: vec![(PANE, BUTTON)],
        axes: vec![PixelRect {
            top: 300.0,
            bottom: 326.0,
            ..CHART
        }],
        pointer: Some(at),
        press: held.then_some(at),
        held,
        pressed: held,
        menu: false,
    }
}

fn show(state: &mut State, frame: StripFrame) -> bool {
    Model::update(state, Intent::StripFrame(frame));
    state.strip_open(PANE)
}

fn open(state: &mut State) -> bool {
    Model::update(state, Intent::OpenStrip(PANE)) != Effects::None
}

fn take(state: &mut State, actions: Vec<StripAction>) -> Vec<StripAction> {
    let taken = state.take_strip(PANE, actions);
    let own = |(tab, side, action)| {
        assert_eq!((tab, side), PANE);
        action
    };
    taken.map(own).collect()
}

/// A state whose strip was opened at second 1 with the pointer on it.
fn opened() -> State {
    let mut state = State::default();
    assert!(!show(&mut state, frame(1.0, ON, false)));
    assert!(open(&mut state));
    assert!(show(&mut state, frame(1.0, ON, false)));
    state
}

#[test]
fn the_strip_lies_right_above_the_time_axis() {
    let strip = strip_rect(CHART, None);
    assert_eq!((strip.top, strip.bottom), (272.0, 300.0));
    let under_panes = PixelRect {
        top: 380.0,
        bottom: 406.0,
        ..CHART
    };
    let strip = strip_rect(CHART, Some(under_panes));
    assert_eq!((strip.top, strip.bottom), (352.0, 380.0));
    let tiny = PixelRect {
        bottom: 5.0,
        ..CHART
    };
    assert_eq!(strip_rect(tiny, None), tiny, "a tiny chart never inverts");

    let foot = PixelRect {
        top: 326.0,
        bottom: 326.0,
        ..CHART
    };
    let axis = PixelRect {
        top: 300.0,
        bottom: 326.0,
        ..CHART
    };
    let row = handle_row(foot, Some(axis));
    assert_eq!((row.top, row.bottom), (278.0, 326.0));
    assert_eq!(handle_row(foot, None), foot);
}

#[test]
fn the_strip_opens_only_for_a_free_hand_on_a_pane_that_has_one() {
    let mut state = State::default();
    assert!(!open(&mut state), "nothing drawn yet");
    show(&mut state, frame(1.0, OFF, true));
    assert!(!open(&mut state), "a button is down");
    show(&mut state, frame(1.1, OFF, false));
    assert!(open(&mut state), "a press on the chart is no axis drag");
    Model::update(&mut state, Intent::CloseStrip);
    assert!(!state.strip_open(PANE));

    show(&mut state, frame(2.0, AXIS, true));
    show(&mut state, frame(2.3, OFF, false));
    assert!(!open(&mut state), "an axis was just dragged");
    show(&mut state, frame(2.5, OFF, false));
    assert!(open(&mut state));
    let other = (7, PaneSide::Time(0));
    assert_eq!(
        Model::update(&mut state, Intent::OpenStrip(other)),
        Effects::None
    );
    assert!(state.strip_open(PANE), "a refusal closes nothing");
}

#[test]
fn the_strip_closes_a_while_after_the_pointer_leaves() {
    let mut state = opened();
    assert!(show(&mut state, frame(5.0, ON, false)), "under the pointer");
    assert!(show(&mut state, frame(6.0, OFF, false)));
    assert!(show(&mut state, frame(6.3, OFF, false)));
    assert!(show(&mut state, frame(6.35, ON, false)), "back in time");
    assert!(show(&mut state, frame(7.0, OFF, false)));
    assert!(!show(&mut state, frame(7.5, OFF, false)), "left for good");

    let mut state = opened();
    show(&mut state, frame(2.0, OFF, true));
    assert!(show(&mut state, frame(3.0, OFF, true)), "dragged off it");
    let menu = StripFrame {
        menu: true,
        ..frame(4.0, OFF, false)
    };
    assert!(show(&mut state, menu), "under its own menu");
    let gone = StripFrame {
        strips: Vec::new(),
        ..frame(4.1, ON, false)
    };
    assert!(!show(&mut state, gone), "its chart went");
}

#[test]
fn a_strip_opened_by_a_key_waits_for_the_pointer() {
    let mut state = State::default();
    show(&mut state, frame(1.0, OFF, false));
    assert!(open(&mut state));
    assert!(show(&mut state, frame(9.0, OFF, false)));
    show(&mut state, frame(9.1, ON, false));
    show(&mut state, frame(9.2, OFF, false));
    assert!(!show(&mut state, frame(9.7, OFF, false)));
}

/// `frame` once the pane shows layout 2.
fn switched(now: f64, at: [f32; 2]) -> StripFrame {
    StripFrame {
        strips: vec![(PANE, strip_rect(CHART, None), LayoutId(2))],
        ..frame(now, at, false)
    }
}

/// The first click of a double click on a tab picks it; the second still finds
/// the strip, and the rename it asks for keeps the strip open.
#[test]
fn a_pick_closes_the_strip_unless_a_rename_follows() {
    let mut state = opened();
    assert!(show(&mut state, switched(3.0, ON)));
    assert!(show(&mut state, switched(3.3, ON)));
    assert!(!show(&mut state, switched(3.5, ON)), "picked");

    let mut state = opened();
    show(&mut state, switched(2.0, ON));
    begin(&mut state, 7, PaneSide::Flow, LayoutId(2));
    assert!(show(&mut state, switched(2.1, OFF)));
    assert!(show(&mut state, switched(9.0, OFF)), "a rename holds it");
}

/// Every click of a quick hand after a pick finds the strip, held over a frame
/// or shorter than one; it closes once the hand rests, or presses elsewhere.
#[test]
fn a_press_on_a_picked_strip_restarts_its_time() {
    for held in [true, false] {
        let press = |now, at| StripFrame {
            press: held.then_some(at),
            held,
            pressed: true,
            ..switched(now, at)
        };
        let mut state = opened();
        assert!(show(&mut state, switched(2.0, ON)), "picked");
        for click in [2.3, 2.6, 2.9] {
            assert!(show(&mut state, press(click, ON)), "{click} held {held}");
            assert!(show(&mut state, switched(click + 0.1, ON)));
        }
        assert!(!show(&mut state, switched(3.5, ON)), "the hand rested");

        let mut state = opened();
        show(&mut state, switched(2.0, ON));
        show(&mut state, press(2.3, OFF));
        assert!(!show(&mut state, switched(2.5, OFF)), "pressed elsewhere");
    }

    let mut state = opened();
    show(&mut state, switched(2.0, ON));
    let menu = |now| StripFrame {
        menu: true,
        ..switched(now, OFF)
    };
    show(&mut state, menu(2.3));
    assert!(show(&mut state, menu(5.0)), "under its own menu");
    assert!(show(&mut state, switched(5.1, OFF)));
    assert!(!show(&mut state, switched(5.6, OFF)), "the menu closed");
}

/// A pick by key or by call closes the strip no pointer ever visited.
#[test]
fn a_pick_off_the_strip_closes_it_too() {
    let mut state = State::default();
    show(&mut state, frame(1.0, OFF, false));
    assert!(open(&mut state));
    assert!(show(&mut state, switched(2.0, OFF)));
    assert!(!show(&mut state, switched(2.5, OFF)));
}

#[test]
fn a_new_layout_leaves_the_strip_open_and_the_next_pick_closes_it() {
    let mut state = opened();
    show(&mut state, frame(2.0, ON, false));
    assert_eq!(take(&mut state, vec![StripAction::Create]).len(), 1);
    show(&mut state, switched(2.1, ON));
    assert!(show(&mut state, switched(3.0, ON)), "added, not picked");
    show(&mut state, frame(4.0, ON, false));
    assert!(!show(&mut state, frame(4.5, ON, false)), "picked");

    let mut state = opened();
    show(&mut state, frame(2.0, ON, false));
    take(&mut state, vec![StripAction::Create]);
    show(&mut state, frame(2.1, ON, false));
    show(&mut state, switched(3.0, ON));
    assert!(
        !show(&mut state, switched(3.5, ON)),
        "picked after a failed `+`"
    );
}

/// Just after the strip opens, a double click on the label reaches a tab or
/// the `+`: it renames and adds nothing, while a quick pick counts.
#[test]
fn the_labels_double_click_reaches_nothing_on_the_strip() {
    let mut state = opened();
    show(&mut state, frame(1.2, ON, false));
    let begin = StripAction::BeginRename(LayoutId(1));
    let late = vec![begin.clone(), StripAction::Create];
    assert!(take(&mut state, late).is_empty());
    let pick = vec![StripAction::Switch(LayoutId(2))];
    assert_eq!(take(&mut state, pick.clone()), pick);
    show(&mut state, frame(1.5, ON, false));
    assert_eq!(take(&mut state, vec![begin.clone()]), [begin]);
}

/// The window menu's rename types on the strip, so it shows with no click, and
/// the strip stays a moment after it for the click that ended it.
#[test]
fn a_rename_shows_the_strip_of_its_own_pane() {
    let mut state = State::default();
    show(&mut state, frame(1.0, OFF, false));
    begin(&mut state, 7, PaneSide::Flow, LayoutId(1));
    assert!(show(&mut state, frame(5.0, OFF, false)));
    assert!(!state.strip_open((7, PaneSide::Time(0))));
    Model::update(&mut state, finish(false, false, true));
    assert!(show(&mut state, frame(5.1, OFF, false)));
    assert!(!show(&mut state, frame(5.6, OFF, false)));
}

/// The button stands in the time row but a press on it drags no axis: it opens the
/// strip, holds it open under the pointer, and a later press closes it. A double
/// click leaves it open.
#[test]
fn the_button_in_the_time_row_opens_and_closes_the_strip() {
    let press = |state: &mut State| Model::update(state, Intent::PressButton(PANE));
    let mut state = State::default();
    show(&mut state, frame(1.0, ON_BUTTON, true));
    show(&mut state, frame(1.1, ON_BUTTON, false));
    assert_ne!(
        press(&mut state),
        Effects::None,
        "opens and focuses its pane"
    );
    assert_eq!(press(&mut state), Effects::None);
    assert!(state.strip_open(PANE), "the second click of a double click");
    assert!(show(&mut state, frame(9.0, ON_BUTTON, false)), "held open");
    assert_eq!(press(&mut state), Effects::None);
    assert!(!state.strip_open(PANE));
}
