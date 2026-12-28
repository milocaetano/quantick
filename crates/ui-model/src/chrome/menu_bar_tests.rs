use super::*;
use crate::Model as _;
fn opened() -> State {
    let mut state = State::default();
    Model::update(
        &mut state,
        Intent::Refresh(Box::new(Snapshot {
            open: true,
            chart_shown: true,
            workspace: Workspace {
                name: quantick_stores::workspaces::DEFAULT_WORKSPACE.into(),
                can_save: true,
                ..Default::default()
            },
            ..Default::default()
        })),
    );
    state
}
#[test]
fn unavailable_rows_cannot_dispatch_even_with_a_stale_intent() {
    let mut state = opened();
    for action in [
        Action::Row(RowId::CommandPalette),
        Action::Row(RowId::CloseReplay),
        Action::Workspace(WorkspaceCommand::SaveTo),
        Action::Workspace(WorkspaceCommand::BeginRename(
            quantick_stores::workspaces::DEFAULT_WORKSPACE.into(),
        )),
    ] {
        assert_eq!(
            Model::update(&mut state, Intent::Events(vec![Event::Activate(action)])),
            Effects::default()
        );
    }
    assert!(state.snapshot.as_ref().unwrap().open);
}
#[test]
fn switches_stay_open_and_commands_close_the_menu() {
    let mut state = opened();
    let effect = Model::update(
        &mut state,
        Intent::Events(vec![Event::Activate(Action::SaveOnExit(true))]),
    );
    assert_eq!(effect.actions, vec![Action::SaveOnExit(true)]);
    assert!(!effect.closed);
    let effect = Model::update(
        &mut state,
        Intent::Events(vec![Event::Activate(Action::Row(RowId::Settings))]),
    );
    assert_eq!(effect.actions, vec![Action::Row(RowId::Settings)]);
    assert!(effect.closed);
    assert_eq!(
        Model::update(
            &mut state,
            Intent::Events(vec![Event::Activate(Action::Row(RowId::Settings))])
        ),
        Effects::default()
    );
}
#[test]
fn keyboard_navigation_resets_when_the_menu_changes_door() {
    let mut state = opened();
    Model::update(
        &mut state,
        Intent::Events(vec![Event::OpenSubmenu(0, SubmenuId::Panels, true)]),
    );
    assert_eq!(state.path[0], Some(SubmenuId::Panels));
    assert_eq!(state.focus_pane, Some(1));
    let mut next = state.snapshot.clone().unwrap();
    next.door = Door::Toolbar;
    next.keyboard = true;
    Model::update(&mut state, Intent::Refresh(Box::new(next)));
    assert_eq!(state.path, [None; 2]);
    assert_eq!(state.focus_pane, Some(0));
    Model::update(&mut state, Intent::Events(vec![Event::Dismiss]));
    assert_eq!(state.path, [None; 2]);
    assert_eq!(state.focus_pane, None);
}
#[test]
fn describing_a_strategy_is_a_row_only_while_its_worker_is_there() {
    use quantick_control_wire::window_menu::SubmenuId;
    let mut state = opened();
    for describe_available in [false, true] {
        let mut snapshot = Snapshot::clone(state.snapshot.as_ref().expect("open"));
        snapshot.describe_available = describe_available;
        Model::update(&mut state, Intent::Refresh(Box::new(snapshot)));
        let panels = state.nodes.iter().find_map(|node| match node {
            Node::Submenu { id, nodes, .. } if *id == SubmenuId::Panels => Some(nodes),
            _ => None,
        });
        let row =
            |node: &Node| matches!(node, Node::Row(row) if row.action == Action::DescribeStrategy);
        let shown = panels.expect("Panels").iter().any(row);
        assert_eq!(shown, describe_available);
    }
}
