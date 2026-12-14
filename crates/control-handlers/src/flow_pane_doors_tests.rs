//! Smoke tests for each control door on session's order-flow pane.
use quantick_orderflow::ConfigDoor;
use quantick_session::pane_flow::test_support::pane;

use crate::bubble_pane::{AssetSave, BubbleLook};
use crate::orderflow::OrderflowEngine;

#[test]
fn the_config_doors_read_and_write_the_one_config() {
    let mut pane = pane();
    let shown = !ConfigDoor::config(&pane).show_legend;
    assert!(ConfigDoor::edit_config(&mut pane, &mut |config| {
        config.show_legend = shown;
    }));
    assert_eq!(ConfigDoor::config(&pane).show_legend, shown);
    assert_eq!(OrderflowEngine::config(&pane), ConfigDoor::config(&pane));
    assert!(
        !ConfigDoor::edit_config(&mut pane, &mut |config| config.show_legend = shown),
        "a write that changes nothing commits nothing"
    );
    assert!(
        OrderflowEngine::book(&pane).1.is_none(),
        "no ladder before capture: an honest absence"
    );
}

#[test]
fn a_preset_is_worn_through_the_bubble_door_and_an_unknown_one_is_refused() {
    let mut pane = pane();
    let theme = quantick_appearance::ResolvedTheme::bundled_dark().orderflow;
    let name = "Binance BTC perpetual spheres";
    BubbleLook::wear_preset(&mut pane, name, true, &theme).expect("a stored preset is worn");
    assert_eq!(pane.look().look_name(), name);
    assert!(BubbleLook::wear_preset(&mut pane, "no such look", true, &theme).is_err());
    assert_eq!(AssetSave::asset_key(&pane), None, "no tab bound an asset");
}
