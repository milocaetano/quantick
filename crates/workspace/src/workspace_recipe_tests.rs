//! Each pane's "Flip on drag" choice as a recipe keeps it: per pane, the
//! default left out of the file, and a file from before the choice reading
//! the defaults.
use super::*;

/// A tab showing one context chart beside the flow chart.
fn pair() -> WorkspaceRecipe {
    WorkspaceRecipe::new_tab_arrangement(DeclaredLayout::TimeAndFlow, &[])
}

fn written(recipe: &WorkspaceRecipe) -> String {
    toml::to_string(recipe).expect("a recipe writes")
}

#[test]
fn a_recipe_from_before_the_choice_reads_the_pane_defaults() {
    let old: WorkspaceRecipe =
        toml::from_str("layout = \"time+flow\"\n[[context_panes]]\n").unwrap();
    assert!(!old.flip_on_drag(0), "the flow pane only zooms");
    assert!(old.flip_on_drag(1), "a context pane flips");
    assert!(old.flip_on_drag(5), "a pane past the recipe flips");
    assert_eq!(old, pair().without_bars(), "nothing else read differently");
}

/// A choice off its pane's default is written on that pane alone and read
/// back there; set back to the default it leaves the file as it was.
#[test]
fn a_moved_choice_round_trips_on_its_own_pane_and_the_default_is_left_out() {
    let rows = [
        ("flow pane on", 0, true, "flip_on_drag = true"),
        ("context pane off", 1, false, "flip_on_drag = false"),
    ];
    for (name, index, on, line) in rows {
        let mut recipe = pair();
        recipe.set_flip_on_drag(index, on);
        let text = written(&recipe);
        assert!(text.contains(line), "{name}: {text}");
        let read: WorkspaceRecipe = toml::from_str(&text).unwrap();
        assert_eq!(read, recipe, "{name}");
        for pane in 0..2 {
            let expected = if pane == index { on } else { pane != 0 };
            assert_eq!(read.flip_on_drag(pane), expected, "{name}: pane {pane}");
        }
        recipe.set_flip_on_drag(index, !on);
        assert_eq!(recipe, pair(), "{name}: the default is no field");
        assert!(!written(&recipe).contains("flip_on_drag"), "{name}");
    }
}

#[test]
fn a_choice_past_the_panes_adds_a_pane_only_when_it_moves() {
    let mut recipe = pair();
    recipe.set_flip_on_drag(3, true);
    assert_eq!(recipe, pair(), "the default needs no pane");
    recipe.set_flip_on_drag(3, false);
    assert_eq!(recipe.context_panes().len(), 3);
    assert!(!recipe.flip_on_drag(3));
    assert!(recipe.flip_on_drag(2), "the padding pane keeps the default");
}

#[test]
fn a_moved_choice_is_a_named_change() {
    let mut moved = pair();
    moved.set_flip_on_drag(1, false);
    assert_eq!(moved.changes_from(&pair()), ["flip on drag"]);
    assert!(pair().changes_from(&pair()).is_empty());
}

/// A save written before `panes`, with a flow drag flip and a context bar
/// rule, reads as the same recipe in today's shape, and writes back only in
/// today's shape, losing nothing.
#[test]
fn a_recipe_saved_with_flow_fields_and_context_panes_reads_as_its_panes() {
    let legacy = include_str!("../fixtures/workspace-recipe/legacy-flow-and-context.toml");
    let panes = include_str!("../fixtures/workspace-recipe/panes.toml");
    let old: WorkspaceRecipe = toml::from_str(legacy).unwrap();
    let new: WorkspaceRecipe = toml::from_str(panes).unwrap();
    assert_eq!(old, new);
    assert!(old.flip_on_drag(0), "the flow flip came across");
    assert_eq!(old.panes[1].bars.as_deref(), Some("time:300000"));
    let text = written(&old);
    for legacy_key in [
        "flow_indicators",
        "context_panes =",
        "flow_bars",
        "flow_flip",
    ] {
        assert!(!text.contains(legacy_key), "{legacy_key} written: {text}");
    }
    assert_eq!(toml::from_str::<WorkspaceRecipe>(&text).unwrap(), old);
}
