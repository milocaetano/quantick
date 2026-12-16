//! The registry is the only place a switch is named: a second switch
//! registered in this file alone reaches the recipe, the signal, the diff,
//! the menu row and the menu choice's wire.
use super::*;
use quantick_chart_interaction::pane::MenuIntent;
use quantick_chart_interaction::pane_menu::Kind;
use quantick_workspace::workspace_recipe::DeclaredLayout;
use std::hash::DefaultHasher;

/// A switch no production code names, over the view's orientation.
const UPSIDE_DOWN: PaneSwitch = PaneSwitch {
    id: "upside_down",
    label: "Upside down",
    hint: "a test switch",
    default: |_| false,
    read: PriceView::is_inverted,
    write: |view, on| {
        let moved = view.is_inverted() != on;
        view.set_inverted(on);
        moved
    },
};
const REGISTRY: &[PaneSwitch] = &[FLIP_ON_DRAG, UPSIDE_DOWN];
/// The context pane of [`pair`].
const CONTEXT: usize = FLOW_PANE + 1;

fn pair() -> WorkspaceRecipe {
    WorkspaceRecipe::new_tab_arrangement(DeclaredLayout::TimeAndFlow, &[])
}

fn opened(index: usize) -> PriceView {
    let mut view = PriceView::default();
    apply(&WorkspaceRecipe::default(), index, &mut view, REGISTRY);
    view
}

fn signal(view: &PriceView) -> u64 {
    let mut hash = DefaultHasher::new();
    hash_into(view, REGISTRY, &mut hash);
    hash.finish()
}

#[test]
fn a_switch_registered_in_test_code_alone_docks_everywhere() {
    let mut view = opened(CONTEXT);
    let wire = serde_json::json!({"set_pane_switch": {"id": "upside_down", "on": true}});
    let MenuIntent::SetPaneSwitch { id, on } = serde_json::from_value(wire).unwrap() else {
        panic!("the wire choice names a pane switch");
    };
    assert_eq!(
        set(&mut view, &id, on, REGISTRY),
        Some(true),
        "the choice moved it"
    );
    assert_eq!(
        set(&mut view, &id, on, REGISTRY),
        Some(false),
        "asked again, nothing moves"
    );
    assert_ne!(signal(&view), signal(&opened(CONTEXT)), "the signal moved");

    let rows = entries(&view, REGISTRY);
    let row = rows.last().expect("one row per switch");
    assert_eq!((rows.len(), row.label.as_str()), (2, "Upside down"));
    assert!(matches!(
        &row.kind,
        Kind::Check { checked: true, choice: MenuIntent::SetPaneSwitch { id, on: false }, .. }
            if id == "upside_down"
    ));

    let mut recipe = pair();
    capture(&mut recipe, CONTEXT, &view, REGISTRY);
    assert_eq!(recipe.changes_from(&pair()), ["upside down"]);
    let text = serde_json::to_string(&recipe).unwrap();
    let read: WorkspaceRecipe = serde_json::from_str(&text).unwrap();
    assert_eq!(read, recipe, "{text}");
    let mut reopened = opened(CONTEXT);
    apply(&read, CONTEXT, &mut reopened, REGISTRY);
    assert!(reopened.is_inverted() && reopened.flips_on_drag());
    let mut flow = opened(FLOW_PANE);
    apply(&read, FLOW_PANE, &mut flow, REGISTRY);
    assert!(!flow.is_inverted(), "the other pane keeps its default");

    assert_eq!(set(&mut view, "no_such_switch", false, REGISTRY), None);
    assert!(
        view.is_inverted() && view.flips_on_drag(),
        "an unknown id moves nothing"
    );
}

/// Captured at its default, a pane keeps no switch, so a recipe that never
/// moved one writes as it did before switches.
#[test]
fn a_pane_on_its_defaults_captures_no_switch() {
    let mut recipe = pair();
    for index in [FLOW_PANE, CONTEXT] {
        capture(&mut recipe, index, &opened(index), REGISTRY);
    }
    assert_eq!(recipe, pair());
}

#[test]
fn flip_on_drag_offers_its_row_with_why_to_turn_it_off() {
    let rows = entries(&PriceView::for_pane(false), AXIS_SWITCHES);
    let [row] = rows.as_slice() else {
        panic!("one row: {rows:?}")
    };
    assert_eq!(row.label, "Flip on drag");
    assert!(
        row.hint
            .as_deref()
            .is_some_and(|hint| hint.contains("resting liquidity"))
    );
}

#[test]
fn a_read_drops_a_switch_held_at_its_default() {
    let mut read = pair();
    read.panes[CONTEXT]
        .switches
        .insert(FLIP_ON_DRAG.id.to_owned(), true);
    read.panes[CONTEXT]
        .switches
        .insert(UPSIDE_DOWN.id.to_owned(), true);
    read.drop_default_switches(|id, index, on| holds_default(id, index, on, REGISTRY));
    assert_eq!(
        read.changes_from(&pair()),
        ["upside down"],
        "only the real change"
    );
    assert!(!read.panes[CONTEXT].switches.contains_key(FLIP_ON_DRAG.id));
}

/// A pane's "Show trades" choice is kept by the recipe a workspace saves and
/// put back on the pane that reopens it; the recipe names only what moved.
#[test]
fn show_trades_survives_a_workspace_save_and_reopen() {
    use quantick_chart_interaction::trade_display::TradeScope;
    let mut view = PriceView::for_pane(false);
    view.trades_mut().set_scope(TradeScope::Session);
    view.trades_mut().broker = true;
    let mut recipe = pair();
    capture(&mut recipe, CONTEXT, &view, PANE_SWITCHES);
    let kept: Vec<_> = recipe.panes[CONTEXT]
        .switches
        .keys()
        .map(String::as_str)
        .collect();
    assert_eq!(kept, ["trades_broker", "trades_journaled"]);
    let mut reopened = PriceView::for_pane(false);
    apply(&recipe, CONTEXT, &mut reopened, PANE_SWITCHES);
    assert_eq!(reopened.trades(), view.trades());
}
