//! Each pane's settings as a recipe keeps them: per pane, the default left
//! out of the file, and a file from before settings reading its old keys.
use super::*;

/// A switch id and its defaults on the flow and context panes; the
/// descriptors are the chart's, the recipe takes their answers.
const FLIP: &str = "flip_on_drag";
fn default(index: usize) -> bool {
    index != FLOW_PANE
}

/// The flip the pane at `index` reads.
fn flip(recipe: &WorkspaceRecipe, index: usize, default: bool) -> bool {
    let kept = recipe.setting(index, FLIP).and_then(toml::Value::as_bool);
    kept.unwrap_or(default)
}

/// Keep switch `id` on the pane at `index`.
fn set(recipe: &mut WorkspaceRecipe, index: usize, id: &str, default: bool, on: bool) {
    recipe.set_setting(index, id, Some(&default.into()), on.into());
}

/// A tab showing one context chart beside the flow chart.
fn pair() -> WorkspaceRecipe {
    WorkspaceRecipe::new_tab_arrangement(DeclaredLayout::TimeAndFlow, &[])
}

fn written(recipe: &WorkspaceRecipe) -> String {
    toml::to_string(recipe).expect("a recipe writes")
}

#[test]
fn a_recipe_naming_no_switch_reads_each_panes_default() {
    let old: WorkspaceRecipe =
        toml::from_str("layout = \"time+flow\"\n[[context_panes]]\n").unwrap();
    for (name, index) in [("flow", 0), ("context", 1), ("past the recipe", 5)] {
        assert_eq!(flip(&old, index, default(index)), default(index), "{name}");
    }
    assert_eq!(old, pair().without_bars(), "nothing else read differently");
}

/// A switch off its pane's default is written on that pane alone and read
/// back there; set back to the default it leaves the file as it was.
#[test]
fn a_moved_switch_round_trips_on_its_own_pane_and_the_default_is_left_out() {
    for (name, index, on) in [("flow pane on", 0, true), ("context pane off", 1, false)] {
        let mut recipe = pair();
        set(&mut recipe, index, FLIP, default(index), on);
        let text = written(&recipe);
        assert!(
            text.contains(&format!("flip_on_drag = {on}")),
            "{name}: {text}"
        );
        let read: WorkspaceRecipe = toml::from_str(&text).unwrap();
        assert_eq!(read, recipe, "{name}");
        for pane in 0..2 {
            let expected = if pane == index { on } else { default(pane) };
            assert_eq!(
                flip(&read, pane, default(pane)),
                expected,
                "{name}: pane {pane}"
            );
        }
        set(&mut recipe, index, FLIP, default(index), !on);
        assert_eq!(recipe, pair(), "{name}: the default is no field");
        assert!(!written(&recipe).contains("settings"), "{name}");
    }
}

#[test]
fn a_switch_past_the_panes_adds_a_pane_only_when_it_moves() {
    let mut recipe = pair();
    set(&mut recipe, 3, FLIP, true, true);
    assert_eq!(recipe, pair(), "the default needs no pane");
    set(&mut recipe, 3, FLIP, true, false);
    assert_eq!(recipe.context_panes().len(), 3);
    assert!(!flip(&recipe, 3, true));
    assert!(flip(&recipe, 2, true), "the padding pane keeps the default");
}

/// A moved switch is named by its id in words, once however many panes
/// moved it.
#[test]
fn a_moved_switch_is_a_named_change() {
    let mut moved = pair();
    set(&mut moved, 0, FLIP, false, true);
    set(&mut moved, 1, FLIP, true, false);
    set(&mut moved, 1, "other_switch", false, true);
    assert_eq!(
        moved.changes_from(&pair()),
        ["flip on drag", "other switch"]
    );
    assert!(pair().changes_from(&pair()).is_empty());
}

/// A save written while each pane kept its drag flip as its own key, or its
/// on/off settings under `switches` beside one footprint style for every
/// pane, reads as today's settings, and writes back only in today's shape.
#[test]
fn a_recipe_saved_before_pane_settings_reads_as_its_settings() {
    let keys = include_str!("../fixtures/workspace-recipe/panes.toml");
    let switches = include_str!("../fixtures/workspace-recipe/switches.toml");
    let old: WorkspaceRecipe = toml::from_str(keys).unwrap();
    assert_eq!(old, toml::from_str(switches).unwrap());
    let style = |index| {
        old.setting(index, "footprint_style")
            .and_then(|word| word.as_str())
    };
    let styles: Vec<_> = (0..3).map(style).collect();
    assert_eq!(styles, [Some("bid_ask"); 3], "every pane took the style");
    let flips: Vec<bool> = (0..3)
        .map(|index| flip(&old, index, default(index)))
        .collect();
    assert_eq!(flips, [true, true, false], "each pane's choice came across");
    let text = written(&old);
    for legacy_key in ["[[panes]]\nflip_on_drag", "switches"] {
        assert!(!text.contains(legacy_key), "{legacy_key} written: {text}");
    }
    assert_eq!(toml::from_str::<WorkspaceRecipe>(&text).unwrap(), old);
    let top: toml::Table = toml::from_str(&text).unwrap();
    assert!(!top.contains_key("footprint_style"), "{text}");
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
    assert!(flip(&old, 0, false), "the flow flip came across");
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

/// The trader's report: a workspace saved while the closed trade marks were a
/// layer read as edited on every tab, though no pane has reported that switch
/// since.
#[test]
fn a_switch_of_a_removed_layer_is_no_edit() {
    let saved: WorkspaceRecipe = toml::from_str(
        "layout = \"flow\"\n[[panes]]\nlayers = { heatmap = true, trade_paint = false }\n",
    )
    .unwrap();
    let mut live = WorkspaceRecipe::default();
    live.panes[0].layers.insert("heatmap".to_owned(), true);
    assert!(saved.holds(&live), "{saved:?}");
}
