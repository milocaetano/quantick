//! The surface calls through a fake window: each reaches its act once and
//! journals that it ran, and a stranger is refused before anything moves.

use super::*;
use crate::test_support::{FakeAccess, FakeWindow, run_call};
use crate::window_act::WindowOwner;
use quantick_control::envelope::ActorContext;
use quantick_control_wire::window_surface::{
    DOCK_TAB_OPEN_CAPABILITY_ID, DOCK_TOGGLE_CAPABILITY_ID, INDICATOR_SETTINGS_CAPABILITY_ID,
    LEGEND_COLLAPSE_CAPABILITY_ID, READBACKS, REPLAY_BROWSER_OPEN_CAPABILITY_ID,
    REPLAY_CLOSE_CAPABILITY_ID, REPLAY_FORMAT_HELP_CAPABILITY_ID, TOOLRAIL_DOCK_SET_CAPABILITY_ID,
    TOOLRAIL_VISIBLE_TOGGLE_CAPABILITY_ID, WINDOW_OPEN_CAPABILITY_ID,
};
use serde_json::{Value, json};

/// The acts a fake window was asked for.
#[derive(Default)]
struct FakeSurfaces {
    acts: Vec<WindowAct>,
    /// The surface is already as asked: an act changes nothing.
    already: bool,
}

struct Door<'a>(&'a mut FakeSurfaces);

impl WindowOwner for Door<'_> {
    fn act(&mut self, act: WindowAct) -> bool {
        self.0.acts.push(act);
        !self.0.already
    }
}

impl Lend<Surfaces> for FakeSurfaces {
    fn lend(&mut self) -> Box<dyn WindowOwner + '_> {
        Box::new(Door(self))
    }
}

type Run =
    fn(&mut FakeSurfaces, &mut FakeAccess, &ActorContext, &Value) -> Result<Value, ControlError>;

#[test]
fn each_call_runs_its_act_once_and_journals_its_capability() {
    let rows: [(&str, WindowAct, Run, Value); 10] = [
        (
            DOCK_TOGGLE_CAPABILITY_ID,
            WindowAct::ToggleDock,
            run_call::<Plain<0>, FakeSurfaces>,
            json!({}),
        ),
        (
            TOOLRAIL_VISIBLE_TOGGLE_CAPABILITY_ID,
            WindowAct::ToggleToolbox,
            run_call::<Plain<1>, FakeSurfaces>,
            json!({}),
        ),
        (
            REPLAY_BROWSER_OPEN_CAPABILITY_ID,
            WindowAct::Open("replay_browser"),
            run_call::<Plain<2>, FakeSurfaces>,
            json!({}),
        ),
        (
            REPLAY_FORMAT_HELP_CAPABILITY_ID,
            WindowAct::Open("replay_format_help"),
            run_call::<Plain<3>, FakeSurfaces>,
            json!({}),
        ),
        (
            REPLAY_CLOSE_CAPABILITY_ID,
            WindowAct::CloseReplay,
            run_call::<Plain<4>, FakeSurfaces>,
            json!({}),
        ),
        (
            LEGEND_COLLAPSE_CAPABILITY_ID,
            WindowAct::ToggleLegend,
            run_call::<Plain<5>, FakeSurfaces>,
            json!({}),
        ),
        (
            WINDOW_OPEN_CAPABILITY_ID,
            WindowAct::Open("discipline"),
            run_call::<WindowOpenInput, FakeSurfaces>,
            json!({ "id": "discipline" }),
        ),
        (
            DOCK_TAB_OPEN_CAPABILITY_ID,
            WindowAct::OpenDockTab(DockTab::Trades),
            run_call::<DockTabInput, FakeSurfaces>,
            json!({ "panel": "trades" }),
        ),
        (
            TOOLRAIL_DOCK_SET_CAPABILITY_ID,
            WindowAct::SetToolboxDock(ToolboxDock::Bottom),
            run_call::<ToolboxDockInput, FakeSurfaces>,
            json!({ "edge": "bottom" }),
        ),
        (
            INDICATOR_SETTINGS_CAPABILITY_ID,
            WindowAct::OpenIndicatorSettings(7),
            run_call::<IndicatorSettingsInput, FakeSurfaces>,
            json!({ "slot": "7" }),
        ),
    ];
    for (capability, act, call, input) in rows {
        let mut host = FakeSurfaces::default();
        let mut access = FakeAccess::default();
        let actor = FakeWindow::assistant();
        let answer = call(&mut host, &mut access, &actor, &input).unwrap();
        assert_eq!(answer, json!({ "changed": true }), "{capability} answer");
        assert_eq!(host.acts, [act], "{capability} act");
        let [event] = &access.events[..] else {
            panic!("{capability} journals one event");
        };
        assert_eq!(
            event.kind.as_str(),
            WINDOW_ACTED_EVENT_KIND,
            "{capability} kind"
        );
        assert_eq!(
            event.payload["capability"], capability,
            "{capability} payload"
        );
    }
}

#[test]
fn a_stranger_is_refused_before_the_window_moves() {
    let mut host = FakeSurfaces::default();
    let mut access = FakeAccess::default();
    let actor = FakeWindow::assistant();
    for (name, refused) in [
        (
            "an unknown panel",
            run_call::<DockTabInput, FakeSurfaces>(
                &mut host,
                &mut access,
                &actor,
                &json!({ "panel": "l2" }),
            ),
        ),
        (
            "the right edge",
            run_call::<ToolboxDockInput, FakeSurfaces>(
                &mut host,
                &mut access,
                &actor,
                &json!({ "edge": "right" }),
            ),
        ),
        (
            "a slot that is not a string number",
            run_call::<IndicatorSettingsInput, FakeSurfaces>(
                &mut host,
                &mut access,
                &actor,
                &json!({ "slot": -1 }),
            ),
        ),
        (
            "a window the table does not hold",
            run_call::<WindowOpenInput, FakeSurfaces>(
                &mut host,
                &mut access,
                &actor,
                &json!({ "id": "nowhere" }),
            ),
        ),
        (
            "a field on a plain call",
            run_call::<Plain<0>, FakeSurfaces>(
                &mut host,
                &mut access,
                &actor,
                &json!({ "extra": 1 }),
            ),
        ),
    ] {
        assert!(refused.is_err(), "{name} is refused");
    }
    assert!(host.acts.is_empty());
    assert!(access.events.is_empty());
}

#[test]
fn every_call_has_a_readback() {
    let rows: Vec<_> = READBACKS.iter().map(|row| row.capability).collect();
    let mut docked: Vec<_> = PLAIN.iter().map(|row| row.0.id).collect();
    docked.extend([
        DOCK_TAB_OPEN_CAPABILITY_ID,
        WINDOW_OPEN_CAPABILITY_ID,
        TOOLRAIL_DOCK_SET_CAPABILITY_ID,
        INDICATOR_SETTINGS_CAPABILITY_ID,
    ]);
    assert_eq!(rows, docked);
}

#[test]
fn an_act_that_changed_nothing_says_so_and_journals_nothing() {
    let mut host = FakeSurfaces {
        already: true,
        ..FakeSurfaces::default()
    };
    let mut access = FakeAccess::default();
    let actor = FakeWindow::assistant();
    let answer =
        run_call::<Plain<4>, FakeSurfaces>(&mut host, &mut access, &actor, &json!({})).unwrap();
    assert_eq!(answer, json!({ "changed": false }));
    assert_eq!(host.acts, [WindowAct::CloseReplay]);
    assert!(access.events.is_empty());
}

#[test]
fn every_window_menu_row_names_a_behaviour_of_the_joined_table() {
    use crate::ui_behaviour_matrix::UI_BEHAVIOURS;
    use quantick_control_wire::{window_menu::ROWS, windows::WINDOWS};
    for row in ROWS {
        assert!(
            UI_BEHAVIOURS.iter().any(|known| known.id == row.behaviour),
            "{} names {}",
            row.label,
            row.behaviour
        );
    }
    for window in WINDOWS {
        assert!(
            UI_BEHAVIOURS
                .iter()
                .any(|known| known.id == window.capability_id),
            "{} names {}",
            window.id,
            window.capability_id
        );
    }
}
