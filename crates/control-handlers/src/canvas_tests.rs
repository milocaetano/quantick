//! The canvas capabilities through a fake canvas: every action is registered,
//! reaches the host as one validated act, and answers a result its own output
//! schema accepts.

use crate::canvas::owner::CanvasOwner;
use crate::canvas::{Canvas, refused, register};
use crate::lend::Lend;
use crate::test_support::FakeAccess;
use quantick_control::error::ControlError;
use quantick_control_host::actions::ActionRegistry;
use quantick_control_host::authority::CAPABILITY_VERSION;
use quantick_control_wire::canvas::{CANVAS_CAPABILITY_IDS, CanvasResult};
use quantick_workspace::canvas::{CanvasCommand, CanvasRect, CanvasState, Drawn, SplitAxis};
use serde_json::{Value, json};

/// `command` on `state`, refused as the wire reads it.
fn act(
    state: &mut CanvasState,
    saved: Option<&CanvasState>,
    drawn: Drawn,
    command: CanvasCommand,
) -> Result<(bool, Option<u32>), ControlError> {
    (state.execute(saved, drawn, command)).map_err(refused)
}

/// A canvas owner that records what reaches it, over a real three-pane state.
struct Recorder<'a>(&'a mut FakeCanvas);

impl CanvasOwner for Recorder<'_> {
    fn state(&self) -> &CanvasState {
        &self.0.state
    }
    fn drawn(&self) -> Drawn {
        Drawn {
            area: CanvasRect::new(0.0, 0.0, 1600.0, 900.0),
            columns: false,
        }
    }
    fn saved(&self) -> Option<CanvasState> {
        None
    }
    fn unsaved(&self) -> bool {
        true
    }
    fn origin(&self) -> (f32, f32) {
        (0.0, 0.0)
    }
    fn monitor(&self, _: CanvasRect) -> Option<String> {
        None
    }
    fn pick_layout(&mut self, preset: &'static quantick_workspace::canvas::LayoutPreset) {
        let preset_id = preset.id.to_owned();
        self.0.acts.push(CanvasCommand::PickLayout { preset_id });
    }
    fn show_widget(&mut self, id: &'static str) -> Result<(), crate::widgets::WidgetError> {
        let widget_id = id.to_owned();
        self.0.acts.push(CanvasCommand::AddWidget { widget_id });
        Ok(())
    }
    fn act(
        &mut self,
        _: Option<&CanvasState>,
        command: CanvasCommand,
    ) -> Result<(bool, Option<u32>), quantick_workspace::canvas::CanvasRefusal> {
        self.0.acts.push(command);
        Ok((true, Some(2)))
    }
    fn open_window_menu(&mut self) -> bool {
        self.0.menu_opened += 1;
        true
    }
    fn picker_read(&self) -> quantick_control_wire::workspace::LayoutPickerResult {
        quantick_control_wire::workspace::LayoutPickerResult {
            open: true,
            workspace: "Flow".to_owned(),
            status: "Saved: Flow".to_owned(),
            unsaved: false,
            current_id: Some("flow".to_owned()),
            saved_id: Some("flow".to_owned()),
            changed: None,
            undo_id: None,
            cells: Vec::new(),
        }
    }
}

struct FakeCanvas {
    acts: Vec<CanvasCommand>,
    menu_opened: usize,
    state: CanvasState,
}

impl Default for FakeCanvas {
    fn default() -> Self {
        let state =
            CanvasState::from_preset(quantick_workspace::canvas::preset("time+time+flow").unwrap());
        Self {
            acts: Vec::new(),
            menu_opened: 0,
            state,
        }
    }
}

impl Lend<Canvas> for FakeCanvas {
    fn lend(&mut self) -> Option<Box<dyn CanvasOwner + '_>> {
        Some(Box::new(Recorder(self)))
    }
}

/// A host that lends nothing: every call is refused.
struct NoCanvas;
impl Lend<Canvas> for NoCanvas {
    fn lend(&mut self) -> Option<Box<dyn CanvasOwner + '_>> {
        None
    }
}

fn rect() -> CanvasRect {
    CanvasRect::new(10.0, 20.0, 300.0, 200.0)
}

/// One valid call per capability, with the act it must reach the host as.
fn calls() -> Vec<(&'static str, Value, Option<CanvasCommand>)> {
    use quantick_control_wire::canvas::*;
    vec![
        (OPEN_WINDOW_MENU_CAPABILITY_ID, json!({}), None),
        (
            PICK_LAYOUT_CAPABILITY_ID,
            json!({"preset_id": "charts-4"}),
            Some(CanvasCommand::PickLayout {
                preset_id: "charts-4".to_owned(),
            }),
        ),
        (
            MINIMIZE_CAPABILITY_ID,
            json!({"slot": 1}),
            Some(CanvasCommand::Minimize { slot: 1 }),
        ),
        (
            MAXIMIZE_CAPABILITY_ID,
            json!({"slot": 1}),
            Some(CanvasCommand::Maximize { slot: 1 }),
        ),
        (
            RESTORE_CAPABILITY_ID,
            json!({"slot": 1}),
            Some(CanvasCommand::Restore { slot: 1 }),
        ),
        (
            REMOVE_CAPABILITY_ID,
            json!({"slot": 1, "confirm": true}),
            Some(CanvasCommand::Remove {
                slot: 1,
                confirm: true,
            }),
        ),
        (
            ADD_WIDGET_CAPABILITY_ID,
            json!({"widget_id": "timeframe-chart"}),
            Some(CanvasCommand::AddWidget {
                widget_id: "timeframe-chart".to_owned(),
            }),
        ),
        (
            FLOAT_CAPABILITY_ID,
            json!({"slot": 1, "rect": {"x": 10.0, "y": 20.0, "w": 300.0, "h": 200.0}}),
            Some(CanvasCommand::Float {
                slot: 1,
                rect: Some(rect()),
            }),
        ),
        (
            DOCK_CAPABILITY_ID,
            json!({"slot": 2, "edge": "left"}),
            Some(CanvasCommand::Dock {
                slot: 2,
                target: quantick_workspace::canvas::DockTarget::Canvas(
                    quantick_workspace::canvas::Edge::Left,
                ),
            }),
        ),
        (
            PARK_CAPABILITY_ID,
            json!({"slot": 2, "corner": "bottom_right"}),
            Some(CanvasCommand::Park {
                slot: 2,
                corner: quantick_workspace::canvas::Corner::BottomRight,
            }),
        ),
        (
            POP_OUT_CAPABILITY_ID,
            json!({"slot": 2, "monitor": "DISPLAY2"}),
            Some(CanvasCommand::PopOut {
                slot: 2,
                monitor: Some("DISPLAY2".to_owned()),
                rect: None,
            }),
        ),
        (
            RETURN_CAPABILITY_ID,
            json!({"slot": 2}),
            Some(CanvasCommand::Return { slot: 2 }),
        ),
        (
            RESIZE_CAPABILITY_ID,
            json!({"slot": 0, "dimension": "width", "share": "0.6"}),
            Some(CanvasCommand::Resize {
                slot: 0,
                axis: SplitAxis::Row,
                share: 0.6,
            }),
        ),
        (
            quantick_control_wire::canvas::SEAM_DRAG_CAPABILITY_ID,
            json!({"path": [0], "index": 0, "travel": "-1600"}),
            Some(CanvasCommand::SeamDrag {
                path: vec![0],
                index: 0,
                travel: -1600.0,
            }),
        ),
    ]
}

#[test]
fn every_canvas_action_is_registered_and_readable() {
    let mut registry = ActionRegistry::<FakeCanvas, FakeAccess>::new();
    register(&mut registry).unwrap();
    let calls = calls();
    assert_eq!(
        calls.iter().map(|(id, _, _)| *id).collect::<Vec<_>>(),
        CANVAS_CAPABILITY_IDS,
        "one call per canvas capability"
    );
    let actor = crate::test_support::FakeWindow::assistant();
    for (id, input, act) in calls {
        let action = registry
            .lookup(id, CAPABILITY_VERSION)
            .unwrap_or_else(|| panic!("{id} is not registered"));
        assert!(!action.descriptor.title.is_empty(), "{id}");
        assert!(!action.descriptor.read_only, "{id} acts");
        action
            .input
            .validate(&input)
            .unwrap_or_else(|error| panic!("{id}: {error:?}"));

        let mut host = FakeCanvas::default();
        let result =
            (action.handler)(&mut host, &mut FakeAccess::default(), &actor, &input).unwrap();
        action
            .output
            .validate(&result)
            .unwrap_or_else(|error| panic!("{id} answered outside its schema: {error:?}"));
        match act {
            None => {
                assert_eq!(host.menu_opened, 1, "{id}");
                assert_eq!(result, json!({"open": true}));
            }
            Some(act) => {
                let picked = matches!(act, CanvasCommand::PickLayout { .. });
                // The owner places a pop-out that named no rectangle.
                if let [CanvasCommand::PopOut { rect, .. }] = host.acts.as_mut_slice() {
                    *rect = None;
                }
                assert_eq!(host.acts, vec![act], "{id}");
                let read: CanvasResult = serde_json::from_value(result).unwrap();
                // Picking the layout it already has changes nothing.
                assert!((read.changed || picked) && read.unsaved, "{id}");
                assert_eq!(read.preset_id.as_deref(), Some("time+time+flow"));
                assert_eq!(read.panes.len(), 3);
            }
        }

        // A host without a canvas refuses rather than pretending.
        let mut nothing = ActionRegistry::<NoCanvas, FakeAccess>::new();
        register(&mut nothing).unwrap();
        let refused = nothing.lookup(id, CAPABILITY_VERSION).unwrap();
        assert!(
            (refused.handler)(&mut NoCanvas, &mut FakeAccess::default(), &actor, &input).is_err(),
            "{id}"
        );
    }
    // The actions and the one read beside them, the layout picker.
    assert_eq!(
        registry.descriptors().count(),
        CANVAS_CAPABILITY_IDS.len() + 1
    );
}

/// The layout picker read reaches the host, answers inside its schema, is
/// read only, and a host without a canvas refuses it.
#[test]
fn the_layout_picker_read_answers_the_hosts_picker() {
    use quantick_control_wire::canvas::LAYOUT_PICKER_CAPABILITY_ID;
    use quantick_control_wire::workspace::LayoutPickerResult;
    let mut registry = ActionRegistry::<FakeCanvas, FakeAccess>::new();
    register(&mut registry).unwrap();
    let actor = crate::test_support::FakeWindow::assistant();
    let action = registry
        .lookup(LAYOUT_PICKER_CAPABILITY_ID, CAPABILITY_VERSION)
        .expect("registered");
    assert!(action.descriptor.read_only);
    assert!(action.input.validate(&json!({"at": 1})).is_err());
    let mut host = FakeCanvas::default();
    let result =
        (action.handler)(&mut host, &mut FakeAccess::default(), &actor, &json!({})).unwrap();
    action.output.validate(&result).unwrap();
    let read: LayoutPickerResult = serde_json::from_value(result).unwrap();
    assert_eq!(read.workspace, "Flow");
    let mut nothing = ActionRegistry::<NoCanvas, FakeAccess>::new();
    register(&mut nothing).unwrap();
    let refused = nothing.lookup(LAYOUT_PICKER_CAPABILITY_ID, CAPABILITY_VERSION);
    assert!(
        (refused.unwrap().handler)(
            &mut NoCanvas,
            &mut FakeAccess::default(),
            &actor,
            &json!({})
        )
        .is_err()
    );
}

#[test]
fn malformed_canvas_calls_never_reach_the_canvas() {
    use quantick_control_wire::canvas::*;
    let mut registry = ActionRegistry::<FakeCanvas, FakeAccess>::new();
    register(&mut registry).unwrap();
    let actor = crate::test_support::FakeWindow::assistant();
    let mut host = FakeCanvas::default();
    for (id, input) in [
        (MINIMIZE_CAPABILITY_ID, json!({"slot": 1, "tab_id": "1"})),
        (MINIMIZE_CAPABILITY_ID, json!({"slot": -1})),
        (DOCK_CAPABILITY_ID, json!({"slot": 1, "edge": "middle"})),
        (DOCK_CAPABILITY_ID, json!({"slot": 1})),
        (DOCK_CAPABILITY_ID, json!({"slot": 1, "beside": 0})),
        (
            DOCK_CAPABILITY_ID,
            json!({"slot": 1, "edge": "left", "swap_with": 0}),
        ),
        (
            DOCK_CAPABILITY_ID,
            json!({"slot": 1, "beside": 0, "side": "top", "swap_with": 0}),
        ),
        (PARK_CAPABILITY_ID, json!({"slot": 1})),
        (
            FLOAT_CAPABILITY_ID,
            json!({"slot": 1, "rect": {"x": 0.0, "y": 0.0, "w": 0.0, "h": 10.0}}),
        ),
        (POP_OUT_CAPABILITY_ID, json!({"slot": 1, "monitor": "  "})),
        (PICK_LAYOUT_CAPABILITY_ID, json!({})),
        (OPEN_WINDOW_MENU_CAPABILITY_ID, json!({"at": "kebab"})),
        (
            RESIZE_CAPABILITY_ID,
            json!({"slot": 0, "dimension": "width", "share": "0"}),
        ),
        (
            RESIZE_CAPABILITY_ID,
            json!({"slot": 0, "dimension": "width", "share": "1"}),
        ),
        (
            RESIZE_CAPABILITY_ID,
            json!({"slot": 0, "dimension": "height", "share": "0.1234567"}),
        ),
        (
            RESIZE_CAPABILITY_ID,
            json!({"slot": 0, "dimension": "depth", "share": "0.5"}),
        ),
        (
            RESIZE_CAPABILITY_ID,
            json!({"slot": 0, "dimension": "width", "share": "-0.5"}),
        ),
        (RESIZE_CAPABILITY_ID, json!({"slot": 0, "share": "0.5"})),
        (
            RESIZE_CAPABILITY_ID,
            json!({"slot": 0, "dimension": "width", "share": 0.6}),
        ),
        (
            RESIZE_CAPABILITY_ID,
            json!({"slot": 0, "dimension": "width", "share": "0.60"}),
        ),
    ] {
        let action = registry.lookup(id, CAPABILITY_VERSION).unwrap();
        assert!(
            (action.handler)(&mut host, &mut FakeAccess::default(), &actor, &input).is_err(),
            "{id} took {input}"
        );
    }
    assert!(host.acts.is_empty());
    assert_eq!(host.menu_opened, 0);
}

/// Each command by hand is a call that hands the owner the same command, to
/// the last bit of a dragged rectangle. On a replay the hand's placing and
/// sizing leave no trace row; an agent's do, and so does every other edit.
#[test]
fn a_command_by_hand_reaches_the_owner_unchanged() {
    use crate::canvas::by_hand;
    use quantick_control_wire::canvas::*;
    use quantick_workspace::canvas::{Corner, DockTarget, Edge};
    let mut registry = ActionRegistry::<FakeCanvas, FakeAccess>::new();
    register(&mut registry).unwrap();
    let actor = crate::test_support::FakeWindow::trader();
    let slot = 1;
    let dropped = CanvasRect::new(-1_920.333_4, 0.1, 640.7, 1.0 / 3.0);
    let beside = |side| DockTarget::Beside { slot: 0, side };
    let commands = (calls().into_iter())
        .filter_map(|(_, _, command)| command)
        .chain(
            [
                DockTarget::Canvas(Edge::Left),
                DockTarget::Canvas(Edge::Right),
                beside(Edge::Top),
                beside(Edge::Bottom),
                DockTarget::Swap(2),
            ]
            .map(|target| CanvasCommand::Dock { slot, target }),
        )
        .chain(
            [
                Corner::TopLeft,
                Corner::TopRight,
                Corner::BottomLeft,
                Corner::BottomRight,
            ]
            .map(|corner| CanvasCommand::Park { slot, corner }),
        )
        .chain([None, Some(dropped)].map(|rect| CanvasCommand::Float { slot, rect }))
        .chain(
            [
                (None, None),
                (Some(r"\\.\DISPLAY2".to_owned()), Some(dropped)),
            ]
            .map(|(monitor, rect)| CanvasCommand::PopOut {
                slot,
                monitor,
                rect,
            }),
        );
    let untraced = [
        FLOAT_CAPABILITY_ID,
        DOCK_CAPABILITY_ID,
        PARK_CAPABILITY_ID,
        POP_OUT_CAPABILITY_ID,
        RESIZE_CAPABILITY_ID,
        SEAM_DRAG_CAPABILITY_ID,
    ];
    let mut seen = std::collections::BTreeSet::new();
    for command in commands {
        let call = by_hand(command.clone());
        let action = registry.lookup(call.id, call.version).unwrap();
        action.input.validate(&call.input).unwrap();
        let mut host = FakeCanvas::default();
        (action.handler)(&mut host, &mut FakeAccess::default(), &actor, &call.input).unwrap();
        // The owner places a pop-out that named no rectangle.
        if let CanvasCommand::PopOut { rect: None, .. } = &command
            && let [CanvasCommand::PopOut { rect, .. }] = host.acts.as_mut_slice()
        {
            *rect = None;
        }
        assert_eq!(host.acts, [command], "{}", call.id);
        let traced = |by_hand| action.traced(false, by_hand).unwrap();
        assert!(traced(false), "{} by an agent", call.id);
        assert_eq!(traced(true), !untraced.contains(&call.id), "{}", call.id);
        seen.insert(call.id);
    }
    // Every canvas command has its call; the window menu is not a command.
    assert_eq!(seen.len(), CANVAS_CAPABILITY_IDS.len() - 1);
}

/// What the launch hooks ask for, as the commands the capabilities take.
#[test]
fn hooks_become_canvas_commands() {
    use crate::canvas::hook_acts;
    use quantick_workspace::canvas::{DockTarget, Edge, surface_widget};
    let acts = hook_acts(
        "add:timeframe-chart; dock:2:left;park:2:bottom_right;pop_out:2;nonsense;dock:2:beside:0:top;dock:2:swap:1;dock:2:beside:0",
    );
    assert_eq!(acts.len(), 6, "{acts:?}");
    let dock = |target| CanvasCommand::Dock { slot: 2, target };
    assert_eq!(acts[1], dock(DockTarget::Canvas(Edge::Left)));
    let beside = DockTarget::Beside {
        slot: 0,
        side: Edge::Top,
    };
    assert_eq!(acts[4], dock(beside));
    assert_eq!(acts[5], dock(DockTarget::Swap(1)));
    assert_eq!(
        surface_widget(&acts[0]),
        None,
        "a chart lands on the canvas"
    );
}

/// A resize reaches the tree's shares through the model the drag moves, reads
/// back as the share sent, and a refusal names its stable reason.
#[test]
fn a_resize_moves_the_tree_share_and_reads_it_back() {
    use crate::canvas::{hook_acts, result};
    use quantick_workspace::canvas::preset;
    let area = Drawn {
        area: CanvasRect::new(0.0, 0.0, 1600.0, 900.0),
        columns: false,
    };
    let mut state = CanvasState::from_preset(preset("charts-2").unwrap());
    let resize = |slot, axis, share| CanvasCommand::Resize { slot, axis, share };
    let wide = resize(0, SplitAxis::Row, 0.7);
    assert_eq!(
        act(&mut state, None, area, wide.clone()),
        Ok((true, Some(0)))
    );
    let read = result(&state, true, Some(0), true, area);
    let share = |slot: usize| {
        read.panes[slot]
            .width_share
            .as_ref()
            .map(|s| s.as_str().to_owned())
    };
    assert_eq!(share(0).as_deref(), Some("0.7"));
    assert_eq!(share(1).as_deref(), Some("0.3"));
    assert_eq!(
        read.panes[0].height_share, None,
        "no split lays them top to bottom"
    );
    assert_eq!(
        read.preset_id.as_deref(),
        Some("charts-2"),
        "still the layout"
    );
    assert_eq!(
        act(&mut state, None, area, wide),
        Ok((false, Some(0))),
        "a repeat"
    );

    let refusal = |error: ControlError| error.context.details.unwrap()["refusal"].clone();
    let tall = resize(0, SplitAxis::Column, 0.5);
    let error = act(&mut state, None, area, tall).unwrap_err();
    assert_eq!(refusal(error), json!("canvas.no_seam"));
    let error = act(&mut state, None, area, resize(9, SplitAxis::Row, 0.5)).unwrap_err();
    assert_eq!(refusal(error), json!("canvas.unknown_pane"));

    let acts = hook_acts("resize:0:width:0.25;resize:0:width:1.5;resize:0:depth:0.5");
    assert_eq!(acts, vec![resize(0, SplitAxis::Row, 0.25)]);
}

/// C16: "1 TF + Flow" is drawn by the column painter, whose split is the
/// tree's row share: the same resize a tree layout takes moves it, and the
/// readback shows the share sent. Its stacked heights stay its own.
#[test]
fn resize_works_on_a_column_layout() {
    use crate::canvas::view;
    use quantick_workspace::canvas::preset;
    let drawn = Drawn {
        area: CanvasRect::new(0.0, 0.0, 1600.0, 900.0),
        columns: true,
    };
    let mut state = CanvasState::from_preset(preset("time+flow").unwrap());
    let resize = CanvasCommand::Resize {
        slot: 0,
        axis: SplitAxis::Row,
        share: 0.6,
    };
    assert_eq!(act(&mut state, None, drawn, resize), Ok((true, Some(0))));
    let read = view(&state, drawn);
    let width = |slot: usize| {
        read.panes[slot]
            .width_share
            .as_ref()
            .map(|share| share.as_str().to_owned())
    };
    assert_eq!(width(0).as_deref(), Some("0.6"));
    assert_eq!(width(1).as_deref(), Some("0.4"));
    assert_eq!(read.preset_id.as_deref(), Some("time+flow"));

    // The stacked charts' heights are the column painter's own: a height
    // resize is refused, naming the call that moves them, and none reads back.
    let mut stacked = CanvasState::from_preset(preset("stack2+flow").unwrap());
    let before = stacked.clone();
    let tall = CanvasCommand::Resize {
        slot: 0,
        axis: SplitAxis::Column,
        share: 0.7,
    };
    let error = act(&mut stacked, None, drawn, tall).unwrap_err();
    assert_eq!(
        error.context.details.unwrap()["refusal"],
        json!("canvas.column_layout")
    );
    assert!((error.context.next_steps.iter()).any(|step| step.contains("layout.pane.resize_pair")));
    assert_eq!(stacked, before, "nothing moved");
    let read = view(&stacked, drawn);
    assert!(read.panes.iter().all(|pane| pane.height_share.is_none()));
}

/// C19: with nine panes on the canvas, floats counted, a pick that needs one
/// more is refused with `canvas.full` and leaves the canvas as it was.
#[test]
fn a_pick_over_the_pane_cap_is_refused() {
    use quantick_workspace::canvas::{MAX_CANVAS_PANES, PaneKind, preset};
    let area = CanvasRect::new(0.0, 0.0, 1600.0, 900.0);
    // One flow pane at most, so the floats are charts: a pick of a flow
    // layout needs a flow pane the canvas does not hold.
    let mut state = CanvasState::from_preset(preset("time").unwrap());
    while state.add(PaneKind::Time, area).is_ok() {}
    assert_eq!(state.panes().len(), MAX_CANVAS_PANES);
    let before = state.clone();
    let pick = CanvasCommand::PickLayout {
        preset_id: "grid4+flow".to_owned(),
    };
    let error = act(
        &mut state,
        None,
        Drawn {
            area,
            columns: false,
        },
        pick,
    )
    .unwrap_err();
    assert_eq!(
        error.context.details.unwrap()["refusal"],
        json!("canvas.full")
    );
    assert_eq!(state, before, "nothing changed");
    let same = CanvasCommand::PickLayout {
        preset_id: "time".to_owned(),
    };
    assert_eq!(
        act(
            &mut state,
            None,
            Drawn {
                area,
                columns: false
            },
            same
        ),
        Ok((false, None)),
        "the layout it already is reads as unchanged, not refused"
    );
}

/// The readback is what the screen shows: a folded chart's strip and the
/// chart beside it, and nothing while a chart is maximized.
#[test]
fn a_tree_share_reads_back_what_the_screen_shows() {
    use crate::canvas::view;
    use quantick_workspace::canvas::preset;
    let drawn = Drawn {
        area: CanvasRect::new(0.0, 0.0, 1600.0, 900.0),
        columns: false,
    };
    let mut state = CanvasState::from_preset(preset("charts-2").unwrap());
    state.minimize(1).unwrap();
    let read = view(&state, drawn);
    let width = |slot: usize| {
        read.panes[slot]
            .width_share
            .as_ref()
            .map(|share| share.as_str().to_owned())
    };
    assert_eq!(width(0).as_deref(), Some("0.985"), "1576 of 1600 points");
    assert_eq!(width(1).as_deref(), Some("0.015"), "the 24-point strip");
    let mut state = CanvasState::from_preset(preset("charts-2").unwrap());
    state.maximize(0).unwrap();
    let read = view(&state, drawn);
    assert!(
        read.panes.iter().all(|pane| pane.width_share.is_none()),
        "a maximized chart sits in no split"
    );
}

/// A host that acts on a real canvas, as the window does.
struct LiveCanvas {
    state: CanvasState,
    drawn: Drawn,
}

struct LiveOwner<'a>(&'a mut LiveCanvas);

impl CanvasOwner for LiveOwner<'_> {
    fn state(&self) -> &CanvasState {
        &self.0.state
    }
    fn drawn(&self) -> Drawn {
        self.0.drawn
    }
    fn saved(&self) -> Option<CanvasState> {
        None
    }
    fn unsaved(&self) -> bool {
        false
    }
    fn origin(&self) -> (f32, f32) {
        (0.0, 0.0)
    }
    fn monitor(&self, _: CanvasRect) -> Option<String> {
        None
    }
    fn pick_layout(&mut self, _: &'static quantick_workspace::canvas::LayoutPreset) {}
    fn show_widget(&mut self, _: &'static str) -> Result<(), crate::widgets::WidgetError> {
        Ok(())
    }
    fn act(
        &mut self,
        saved: Option<&CanvasState>,
        command: CanvasCommand,
    ) -> Result<(bool, Option<u32>), quantick_workspace::canvas::CanvasRefusal> {
        self.0.state.execute(saved, self.0.drawn, command)
    }
    fn open_window_menu(&mut self) -> bool {
        false
    }
    fn picker_read(&self) -> quantick_control_wire::workspace::LayoutPickerResult {
        panic!("the live canvas is not asked for the picker")
    }
}

impl Lend<Canvas> for LiveCanvas {
    fn lend(&mut self) -> Option<Box<dyn CanvasOwner + '_>> {
        Some(Box::new(LiveOwner(self)))
    }
}

/// C13: a docked chart floated, then docked beside a named chart over the
/// control plane, reads back docked and stands beside it; a swap names its
/// partner, and a target that is not docked is refused by its stable code.
#[test]
fn dock_beside_a_named_pane_round_trips() {
    use quantick_control_wire::canvas::{DOCK_CAPABILITY_ID, FLOAT_CAPABILITY_ID};
    use quantick_workspace::canvas::preset;
    let area = CanvasRect::new(0.0, 0.0, 1600.0, 900.0);
    let mut host = LiveCanvas {
        state: CanvasState::from_preset(preset("time+time+flow").unwrap()),
        drawn: Drawn {
            area,
            columns: false,
        },
    };
    let mut registry = ActionRegistry::<LiveCanvas, FakeAccess>::new();
    register(&mut registry).unwrap();
    let actor = crate::test_support::FakeWindow::assistant();
    let call = |host: &mut LiveCanvas, id: &str, input: Value| {
        let action = registry.lookup(id, CAPABILITY_VERSION).unwrap();
        action.input.validate(&input).unwrap();
        (action.handler)(host, &mut FakeAccess::default(), &actor, &input)
    };
    let mode = |read: &Value, slot: u32| {
        let panes = read["panes"].as_array().unwrap().iter();
        let pane = panes.clone().find(|pane| pane["slot"] == slot).unwrap();
        pane["mode"].as_str().unwrap().to_owned()
    };
    let read = call(&mut host, FLOAT_CAPABILITY_ID, json!({"slot": 0})).unwrap();
    assert_eq!(mode(&read, 0), "floating");
    let beside = json!({"slot": 0, "beside": 2, "side": "bottom"});
    let read = call(&mut host, DOCK_CAPABILITY_ID, beside).unwrap();
    assert_eq!(mode(&read, 0), "docked");
    assert_eq!(read["slot"], 0);
    let rects = host.state.rects(area);
    let at = |held| rects.iter().find(|(slot, _)| *slot == held).unwrap().1;
    let (flow, docked) = (at(2), at(0));
    assert_eq!((docked.x, docked.w), (flow.x, flow.w), "under the flow");
    assert_eq!(flow.bottom(), docked.y, "beside the named chart, below it");

    call(&mut host, FLOAT_CAPABILITY_ID, json!({"slot": 1})).unwrap();
    let swap = json!({"slot": 1, "swap_with": 2});
    let read = call(&mut host, DOCK_CAPABILITY_ID, swap).unwrap();
    assert_eq!(
        (mode(&read, 1), mode(&read, 2)),
        ("docked".to_owned(), "floating".to_owned())
    );
    let gone = json!({"slot": 2, "beside": 9, "side": "left"});
    let error = call(&mut host, DOCK_CAPABILITY_ID, gone).unwrap_err();
    assert_eq!(
        error.context.details.unwrap()["refusal"],
        json!("canvas.unknown_pane")
    );
}

/// The add a second order flow would make is refused by its stable code,
/// and no pane is added.
#[test]
fn a_second_flow_is_refused_over_the_control_plane() {
    use quantick_workspace::canvas::preset;
    let drawn = Drawn {
        area: CanvasRect::new(0.0, 0.0, 1600.0, 900.0),
        columns: false,
    };
    let mut state = CanvasState::from_preset(preset("time+flow").unwrap());
    let before = state.clone();
    let add = CanvasCommand::AddWidget {
        widget_id: "order-flow".to_owned(),
    };
    let error = act(&mut state, None, drawn, add).unwrap_err();
    assert_eq!(
        error.context.details.unwrap()["refusal"],
        json!("canvas.second_flow")
    );
    assert_eq!(state, before);
}

/// `canvas.seam.drag` runs the hand's drag: travel past the threshold folds
/// the far chart and names it, exactly at the threshold the chart stays
/// open, travel back from the rail reopens it, and a maximized chart leaves
/// no seam to drag.
#[test]
fn a_seam_drag_call_folds_past_the_threshold_and_reopens_back() {
    use quantick_workspace::canvas::{self, COLLAPSE_AT_PX};
    let area = CanvasRect::new(0.0, 0.0, 1600.0, 900.0);
    let drawn = Drawn {
        area,
        columns: false,
    };
    let mut state = CanvasState::from_preset(canvas::preset("charts-2").unwrap());
    let drag = |travel| CanvasCommand::SeamDrag {
        path: Vec::new(),
        index: 0,
        travel,
    };
    let at = 800.0 - COLLAPSE_AT_PX;
    assert_eq!(
        act(&mut state, None, drawn, drag(at)).unwrap(),
        (true, None)
    );
    assert!(state.railed().is_empty(), "exactly at the threshold: open");
    let folded = act(&mut state, None, drawn, drag(1.0)).unwrap();
    assert_eq!(folded, (true, Some(1)), "past it the far chart folds");
    assert!(state.railed().contains(&1));
    let panes = crate::canvas::view(&state, drawn).panes;
    let railed: Vec<_> = (panes.iter())
        .map(|pane| (pane.slot, pane.railed))
        .collect();
    assert_eq!(
        railed,
        [(0, false), (1, true)],
        "the readback names the rail"
    );
    let back = act(&mut state, None, drawn, drag(-400.0)).unwrap();
    assert_eq!(back, (true, Some(1)), "dragged back it reopens");
    assert!(state.railed().is_empty());
    state.maximize(0).unwrap();
    let refused = act(&mut state, None, drawn, drag(10.0)).unwrap_err();
    let code = refused
        .context
        .details
        .as_ref()
        .map(|details| details["refusal"].clone());
    assert_eq!(code, Some(serde_json::json!("canvas.no_seam")));
}

/// The readback lists every seam as `canvas.seam.drag` addresses it, which
/// way it moves, whether it can, and the rail beside it; a maximized chart
/// leaves none.
#[test]
fn the_readback_lists_each_seam_with_its_address_and_rail() {
    use quantick_control_wire::workspace::{CanvasDimension, CanvasSeamDto};
    use quantick_workspace::canvas;
    let drawn = Drawn {
        area: CanvasRect::new(0.0, 0.0, 1600.0, 900.0),
        columns: false,
    };
    let mut state = CanvasState::from_preset(canvas::preset("grid4+flow").unwrap());
    let seam = |path: Vec<u32>, index, dimension, rail_slot| CanvasSeamDto {
        path,
        index,
        dimension,
        resizable: true,
        rail_slot,
    };
    let (width, height) = (CanvasDimension::Width, CanvasDimension::Height);
    assert_eq!(
        crate::canvas::view(&state, drawn).seams,
        [
            seam(vec![], 0, width, None),
            seam(vec![0], 0, height, None),
            seam(vec![0, 0], 0, width, None),
            seam(vec![0, 1], 0, width, None),
        ]
    );
    let drag = CanvasCommand::SeamDrag {
        path: vec![0, 0],
        index: 0,
        travel: -2000.0,
    };
    assert_eq!(act(&mut state, None, drawn, drag).unwrap(), (true, Some(0)));
    let seams = crate::canvas::view(&state, drawn).seams;
    assert_eq!(
        seams[2],
        seam(vec![0, 0], 0, width, Some(0)),
        "beside its rail"
    );
    state.maximize(4).unwrap();
    assert!(crate::canvas::view(&state, drawn).seams.is_empty());
}
