//! The surface calls through a fake window: each reaches its act once and
//! journals that it ran, and a stranger is refused before anything moves.

use super::*;
use crate::test_support::{FakeAccess, FakeWindow};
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

fn run<C: Call<FakeSurfaces>>(
    host: &mut FakeSurfaces,
    access: &mut FakeAccess,
    actor: &ActorContext,
    input: &Value,
) -> Result<Value, ControlError> {
    crate::call::handler::<C, FakeSurfaces, FakeAccess>()(host, access, actor, input)
}

type Run =
    fn(&mut FakeSurfaces, &mut FakeAccess, &ActorContext, &Value) -> Result<Value, ControlError>;

#[test]
fn each_call_runs_its_act_once_and_journals_its_capability() {
    let rows: [(&str, WindowAct, Run, Value); 10] = [
        (
            DOCK_TOGGLE_CAPABILITY_ID,
            WindowAct::ToggleDock,
            run::<Plain<0>>,
            json!({}),
        ),
        (
            TOOLRAIL_VISIBLE_TOGGLE_CAPABILITY_ID,
            WindowAct::ToggleToolbox,
            run::<Plain<1>>,
            json!({}),
        ),
        (
            REPLAY_BROWSER_OPEN_CAPABILITY_ID,
            WindowAct::Open("replay_browser"),
            run::<Plain<2>>,
            json!({}),
        ),
        (
            REPLAY_FORMAT_HELP_CAPABILITY_ID,
            WindowAct::Open("replay_format_help"),
            run::<Plain<3>>,
            json!({}),
        ),
        (
            REPLAY_CLOSE_CAPABILITY_ID,
            WindowAct::CloseReplay,
            run::<Plain<4>>,
            json!({}),
        ),
        (
            LEGEND_COLLAPSE_CAPABILITY_ID,
            WindowAct::ToggleLegend,
            run::<Plain<5>>,
            json!({}),
        ),
        (
            WINDOW_OPEN_CAPABILITY_ID,
            WindowAct::Open("discipline"),
            run::<WindowOpenInput>,
            json!({ "id": "discipline" }),
        ),
        (
            DOCK_TAB_OPEN_CAPABILITY_ID,
            WindowAct::OpenDockTab(DockTab::Trades),
            run::<DockTabInput>,
            json!({ "panel": "trades" }),
        ),
        (
            TOOLRAIL_DOCK_SET_CAPABILITY_ID,
            WindowAct::SetToolboxDock(ToolboxDock::Bottom),
            run::<ToolboxDockInput>,
            json!({ "edge": "bottom" }),
        ),
        (
            INDICATOR_SETTINGS_CAPABILITY_ID,
            WindowAct::OpenIndicatorSettings(7),
            run::<IndicatorSettingsInput>,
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
            run::<DockTabInput>(&mut host, &mut access, &actor, &json!({ "panel": "l2" })),
        ),
        (
            "the right edge",
            run::<ToolboxDockInput>(&mut host, &mut access, &actor, &json!({ "edge": "right" })),
        ),
        (
            "a slot that is not a string number",
            run::<IndicatorSettingsInput>(&mut host, &mut access, &actor, &json!({ "slot": -1 })),
        ),
        (
            "a window the table does not hold",
            run::<WindowOpenInput>(&mut host, &mut access, &actor, &json!({ "id": "nowhere" })),
        ),
        (
            "a field on a plain call",
            run::<Plain<0>>(&mut host, &mut access, &actor, &json!({ "extra": 1 })),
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
    let answer = run::<Plain<4>>(&mut host, &mut access, &actor, &json!({})).unwrap();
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
