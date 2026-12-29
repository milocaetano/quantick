use super::*;
#[test]
fn legacy_tab_names_and_absent_fields_keep_their_original_defaults() {
    let literal = "feed = \"binance\"\nsymbol = \"TESTUSDT\"\nlayout = \"time+flow\"\nflow_bars = \"tick:50\"\n";
    let tab: SavedTab = toml::from_str(literal).unwrap();
    assert_eq!(
        tab,
        SavedTab::new(
            "binance",
            "TESTUSDT",
            DeclaredLayout::TimeAndFlow,
            "tick:50"
        ),
        "the constructor is the tab a file naming only the required fields reads"
    );
    assert_eq!(tab.layout, DeclaredLayout::TimeAndFlow);
    assert!(!tab.context_collapsed);
    assert!(!tab.flow_collapsed);
    assert!(tab.context_heights.is_empty());
    assert!(tab.context_panes_collapsed.is_empty());
    assert_eq!(tab.focus_slot, 0);
    assert_eq!(tab.flow_layout, None);
    assert!(tab.context_layouts.is_empty());
    assert!(tab.context_bars.is_empty());
    assert_eq!((&tab.workspace, &tab.workspace_copy), (&None, &None));
    assert_eq!(
        toml::to_string(&tab).unwrap(),
        concat!(
            "feed = \"binance\"\n",
            "symbol = \"TESTUSDT\"\n",
            "layout = \"time+flow\"\n",
            "context_collapsed = false\n",
            "flow_collapsed = false\n",
            "context_heights = []\n",
            "context_panes_collapsed = []\n",
            "focus_slot = 0\n",
            "flow_bars = \"tick:50\"\n",
            "context_bars = []\n",
            "context_layouts = []\n",
            "flow_legend_collapsed = false\n",
            "time_legend_collapsed = false\n"
        )
    );
}
#[test]
fn a_tab_with_a_marked_copy_round_trips_through_the_file() {
    let mut tab: SavedTab = toml::from_str(
        "feed = \"mt5\"\nsymbol = \"WINV26\"\nlayout = \"flow\"\nflow_bars = \"tick:50\"\n",
    )
    .unwrap();
    tab.workspace = Some("Scalp".to_owned());
    tab.workspace_copy = Some(WorkspaceRecipe {
        layout: DeclaredLayout::Time,
        ..WorkspaceRecipe::default()
    });
    let text = toml::to_string(&tab).unwrap();
    assert_eq!(toml::from_str::<SavedTab>(&text).unwrap(), tab);
}
#[test]
fn old_chrome_keeps_legacy_right_dock_and_progressive_default() {
    let chrome: SavedChrome = toml::from_str(
        r#"
timezone_minutes = -180
dock_visible = true
rail_visible = true
rail_dock = "right"
perf_readings = false
"#,
    )
    .unwrap();
    assert_eq!(chrome.rail_dock, SavedRailDock::Right);
    assert!(chrome.progressive_history);
    assert!(!chrome.venue_lead_in);
    assert_eq!(chrome.inspector_position, None);
    assert_eq!(chrome.record_deals, None);
}

/// A Settings switch with no field of its own is kept by name, only while off
/// its default, so a file no such switch moved is written as it was before.
#[test]
fn a_switch_without_a_field_is_saved_by_name_while_off_its_default() {
    let mut chrome = SavedChrome::new(0, false, true, SavedRailDock::Left, false);
    let before = toml::to_string(&chrome).unwrap();
    assert!(!before.contains("switches"), "{before}");
    assert_eq!(chrome.switch("a_new_switch"), None);
    chrome.set_switch("a_new_switch", true, false);
    let read: SavedChrome = toml::from_str(&toml::to_string(&chrome).unwrap()).unwrap();
    assert_eq!(read.switch("a_new_switch"), Some(true));
    chrome.set_switch("a_new_switch", false, false);
    assert_eq!(toml::to_string(&chrome).unwrap(), before);
}

/// An old L2 dock tab opens no panel from a hidden dock or a hidden flow pane.
#[test]
fn an_old_dock_tab_that_was_not_showing_opens_no_panel() {
    let tab = SavedTab::new("binance", "BTCUSDT", DeclaredLayout::Flow, "tick:50");
    let mut chrome = SavedChrome {
        dock_tab: Some(SavedDockTab::L2),
        dock_visible: false,
        ..SavedChrome::new(0, false, true, SavedRailDock::Left, false)
    };
    assert!(
        !tab.restored_panel(Some(&chrome), true).is_open(),
        "hidden dock"
    );
    chrome.dock_visible = true;
    assert!(
        !tab.restored_panel(Some(&chrome), false).is_open(),
        "no flow pane"
    );
    assert!(
        tab.restored_panel(Some(&chrome), true).is_open(),
        "on screen"
    );
}

/// An old L2 or Bubbles dock tab on screen opens the panel on its own section.
#[test]
fn an_old_l2_or_bubbles_dock_tab_opens_the_panel_on_its_section() {
    let tab = SavedTab::new("binance", "BTCUSDT", DeclaredLayout::Flow, "tick:50");
    for (old, section) in [
        (SavedDockTab::L2, PanelSection::L2),
        (SavedDockTab::Bubbles, PanelSection::Bubbles),
    ] {
        let chrome = SavedChrome {
            dock_tab: Some(old),
            dock_visible: true,
            ..SavedChrome::new(0, false, true, SavedRailDock::Left, false)
        };
        let mut panel = tab.restored_panel(Some(&chrome), true);
        assert!(panel.is_open(), "{old:?}");
        let mut folds = AssetFolds::default();
        assert_eq!(panel.take_request("BTCUSDT", &mut folds), Some(section));
    }
}
