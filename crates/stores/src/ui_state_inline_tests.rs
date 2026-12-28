use super::*;
use quantick_workspace::arrangement_document::{
    LAYOUT_UNRECORDED, SavedChrome, SavedDockTab, SavedFocus, SavedRailDock,
};
use quantick_workspace::workspace_document::{
    MAX_WORKSPACE_NAME, NamedArrangement, clean_workspace_name,
};
use std::path::PathBuf;

fn temp_path(name: &str) -> PathBuf {
    crate::scratch::thread_dir("ui-state").join(format!("{name}.toml"))
}

fn sample() -> Workspace {
    Workspace::new(
        true,
        Some([1600.0, 900.0]),
        1,
        vec![
            SavedTab {
                split_fraction: Some(0.5),
                focus: Some(SavedFocus::Flow),
                time_bars: Some("time:1m".to_owned()),
                ..SavedTab::new("binance", "BTCUSDT", DeclaredLayout::TimeAndFlow, "tick:50")
            },
            SavedTab::new("binance", "ETHUSDT", DeclaredLayout::Flow, "dollar:500000"),
        ],
        Some(SavedChrome {
            dock_tab: Some(SavedDockTab::Trading),
            progressive_history: false,
            inspector_position: Some([412.5, 640.0]),
            ..SavedChrome::new(-180, true, true, SavedRailDock::Left, true)
        }),
    )
    .with_replay_folder(Some("D:/tape".to_owned()))
    .with_replay_day_before(Some(false))
    .with_favorites(vec!["parallel-channel".to_owned()])
    .with_recent(vec!["D:/desk/scalp.qws.toml".to_owned()])
}

#[test]
fn a_saved_workspace_comes_back_exactly() {
    let path = temp_path("round-trip");
    assert!(save(&path, &sample()).is_ok());
    assert_eq!(load(&path), sample());
    let _ = std::fs::remove_file(&path);
}

/// Why [`LAYOUT_UNRECORDED`] is a sentinel and not a `None`, pinned so
/// nobody tidies the field back into a `Vec<Option<u64>>`.
///
/// TOML has no null. The crate skips a `None` struct *field* — which is
/// why [`SavedTab::flow_layout`] may be one — but has nowhere to put a
/// hole inside an *array*, and answers with an error that costs the whole
/// file. The repo's own pattern for a rule the compiler cannot see:
/// `crates/guards/src/encoding.rs`, `fmath_guard.rs`, this.
#[test]
fn toml_cannot_write_a_hole_inside_an_array() {
    #[derive(Serialize)]
    struct Field {
        slot: Option<u64>,
    }
    #[derive(Serialize)]
    struct Array {
        slots: Vec<Option<u64>>,
    }
    assert!(
        toml::to_string_pretty(&Field { slot: None }).is_ok(),
        "a None field is skipped, which is what flow_layout relies on"
    );
    assert!(
        toml::to_string_pretty(&Array {
            slots: vec![Some(1), None],
        })
        .is_err(),
        "if this ever passes, context_layouts may go back to Vec<Option<u64>>"
    );
}

/// A pane whose layout the session has not settled yet must not cost the
/// trader the file.
///
/// `save` answers a serialize error by writing *nothing* — every tab,
/// every bookmark, the lot — and TOML has no null inside an array, so a
/// hole in the per-pane layouts used to be exactly that error. The hole
/// travels as [`LAYOUT_UNRECORDED`] and reads back as one.
#[test]
fn a_context_pane_with_no_layout_yet_still_saves_the_workspace() {
    let path = temp_path("unseeded-pane-layout");
    let mut workspace = sample();
    workspace.tabs[0].context_layouts = vec![LAYOUT_UNRECORDED, 7, LAYOUT_UNRECORDED];
    assert!(
        save(&path, &workspace).is_ok(),
        "a hole in the per-pane layouts must not stop the whole workspace reaching disk"
    );
    let back = load(&path);
    assert_eq!(
        back.tabs[0].context_layouts,
        vec![LAYOUT_UNRECORDED, 7, LAYOUT_UNRECORDED],
        "and the holes come back where they were, so slot 1 is still slot 1"
    );
    assert_eq!(
        back.tabs[0].flow_bars, workspace.tabs[0].flow_bars,
        "the rest of the tab reached disk too"
    );
    let _ = std::fs::remove_file(&path);
}

/// The whole point of the field: it survives the trip to disk, so the next
/// launch opens the browser on the folder the trader chose rather than on
/// nowhere.
#[test]
fn the_replay_folder_survives_a_round_trip() {
    let path = temp_path("replay-folder");
    assert!(save(&path, &sample()).is_ok());
    let loaded = load(&path);
    assert_eq!(loaded.replay_folder.as_deref(), Some("D:/tape"));
    // The other standing choice about how a recording opens. A serde field
    // that never round-trips is a setting the trader re-makes every launch,
    // and it fails silently — nothing reads back what was never written.
    assert_eq!(loaded.replay_day_before, Some(false));
    let _ = std::fs::remove_file(&path);
}

/// A workspace written before the field existed is a workspace with no
/// pick — not an unreadable one, and not a pick of "".
#[test]
fn a_file_from_before_the_field_has_no_pick() {
    let path = temp_path("older-file");
    let mut older = sample();
    older.replay_folder = None;
    assert!(save(&path, &older).is_ok());
    let body = std::fs::read_to_string(&path).expect("written");
    assert!(
        !body.contains("replay_folder"),
        "an absent pick writes no key: {body}"
    );
    assert_eq!(load(&path).replay_folder, None);
    let _ = std::fs::remove_file(&path);
}

/// The whole point of moving the field up: a star clicked once is still
/// there at the next launch, whatever the arrangement did in between.
#[test]
fn the_starred_tools_survive_a_round_trip() {
    let path = temp_path("favorites");
    assert!(save(&path, &sample()).is_ok());
    assert_eq!(
        load(&path).favorite_tools,
        vec!["parallel-channel".to_owned()]
    );
    let _ = std::fs::remove_file(&path);
}

/// The Open-recent menu is only useful if it is still there tomorrow.
#[test]
fn the_recent_workspace_list_survives_a_restart() {
    let path = temp_path("recent");
    assert!(save(&path, &sample()).is_ok());
    assert_eq!(
        load(&path).recent_workspaces,
        vec!["D:/desk/scalp.qws.toml".to_owned()]
    );
    let _ = std::fs::remove_file(&path);
}

/// A workspace written before the list existed is a workspace with no
/// recents, not an unreadable one.
#[test]
fn a_file_from_before_the_recent_list_still_loads() {
    let path = temp_path("pre-recent");
    std::fs::write(&path, "version = 1\ntabs = []\n").unwrap();
    assert!(load(&path).recent_workspaces.is_empty());
    let _ = std::fs::remove_file(&path);
}

/// The reach the trader picked comes back at the next launch, and the
/// default writes no key at all.
///
/// Both halves matter. A reach that did not survive a restart would have
/// to be re-picked every morning, and a default written down would turn a
/// silent file into an opinion the moment the default moved.
#[test]
fn the_history_reach_survives_a_save_and_a_reload() {
    let path = temp_path("history-reach-chrome");
    let mut workspace = sample();
    let chrome = workspace.chrome.as_mut().expect("the sample has chrome");
    chrome.history_reach = Some("previous-session".to_owned());
    chrome.venue_lead_in = true;
    save(&path, &workspace).unwrap();
    let text = std::fs::read_to_string(&path).expect("the file was written");
    assert!(
        text.contains("previous-session"),
        "the token is what is written, never the menu's wording:\n{text}"
    );
    let reloaded = load(&path).chrome.expect("the chrome came back");
    assert_eq!(reloaded.history_reach.as_deref(), Some("previous-session"));
    assert!(reloaded.venue_lead_in);

    // The default is silence.
    save(&path, &sample()).unwrap();
    let text = std::fs::read_to_string(&path).expect("the file was written");
    assert!(
        !text.contains("history_reach"),
        "a default reach writes no key:\n{text}"
    );
    let reloaded = load(&path).chrome.expect("the chrome came back");
    assert_eq!(reloaded.history_reach, None);
    assert!(!reloaded.venue_lead_in, "and the lead-in stays off");
    let _ = std::fs::remove_file(&path);
}

/// A workspace written before the progressive switch existed says nothing
/// about it. Silence is not a choice, and reading it as "off" would hand
/// the trader back the wait this feature removes.
#[test]
fn a_workspace_written_before_the_switch_reopens_progressive() {
    let path = temp_path("pre-progressive-chrome");
    std::fs::write(
        &path,
        concat!(
            "version = 1\n",
            "tabs = []\n",
            "[chrome]\n",
            "timezone_minutes = -180\n",
            "dock_visible = true\n",
            "rail_visible = true\n",
            "rail_dock = \"left\"\n",
            "perf_readings = true\n",
        ),
    )
    .unwrap();
    let chrome = load(&path).chrome.expect("the chrome section is readable");
    assert!(
        chrome.progressive_history,
        "a missing field means the trader never chose the slower path"
    );
    let _ = std::fs::remove_file(&path);
}

/// A catalogue with one feed and two symbols — enough to be selective
/// about what a saved workspace is allowed to reopen.
/// The divider's range a test restores into: any clamp will do, since
/// the rule under test is that the file's value goes through it.
fn clamp(fraction: f32) -> f32 {
    fraction.clamp(0.2, 0.8)
}

fn catalogue() -> AppConfig {
    AppConfig::with_feeds(
        "binance",
        "BTCUSDT",
        vec![crate::config::FeedConfig::new(
            "binance",
            "Binance",
            crate::config::ProviderKind::Binance,
            &["BTCUSDT", "ETHUSDT"],
        )],
    )
}

#[test]
fn a_market_the_configuration_no_longer_offers_is_not_reopened() {
    let mut workspace = sample();
    workspace.tabs.push(SavedTab::new(
        "a-venue-that-was-removed",
        "BTCUSDT",
        DeclaredLayout::Flow,
        "tick:50",
    ));
    workspace.tabs.push(SavedTab::new(
        "binance",
        "A-SYMBOL-THE-VENUE-DELISTED",
        DeclaredLayout::Flow,
        "tick:50",
    ));
    let restored = restore(workspace, &catalogue(), clamp);
    assert_eq!(
        restored.tabs.len(),
        2,
        "only the markets the catalogue still offers come back"
    );
    assert!(
        restored
            .tabs
            .iter()
            .all(|tab| tab.feed == "binance" && tab.symbol.ends_with("USDT")),
        "a stale entry must not survive as a dead tab"
    );
    assert_eq!(restored.parked.len(), 2, "both wait in the file instead");
}

#[test]
fn a_bar_rule_no_control_could_produce_costs_that_tab_its_place() {
    let mut workspace = sample();
    workspace.tabs[1].flow_bars = "tick:0".to_owned();
    let restored = restore(workspace, &catalogue(), clamp);
    assert_eq!(restored.tabs.len(), 1);
    assert_eq!(restored.tabs[0].symbol, "BTCUSDT");
}

#[test]
fn a_time_pane_interval_that_no_longer_parses_costs_the_pane_not_the_market() {
    let mut workspace = sample();
    workspace.tabs[0].time_bars = Some("time:999h".to_owned());
    let restored = restore(workspace, &catalogue(), clamp);
    assert_eq!(
        restored.tabs.len(),
        2,
        "the market survives its second pane's parameter"
    );
    assert_eq!(
        restored.tabs[0].time_bars, None,
        "and opens on the header default instead"
    );
}

#[test]
fn a_hand_edited_divider_is_brought_back_inside_the_range_the_drag_enforces() {
    let mut workspace = sample();
    workspace.tabs[0].split_fraction = Some(0.99);
    workspace.tabs[1].split_fraction = Some(-3.0);
    let restored = restore(workspace, &catalogue(), clamp);
    // Exactly where the divider's own clamp would have left it — the
    // file may not reach a split a drag could not produce.
    assert_eq!(restored.tabs[0].split_fraction, Some(clamp(0.99)));
    assert_eq!(restored.tabs[1].split_fraction, Some(clamp(-3.0)));
}

#[test]
fn the_active_tab_never_points_past_what_survived() {
    let mut workspace = sample();
    workspace.active_tab = 7;
    workspace.tabs.truncate(1);
    assert_eq!(restore(workspace, &catalogue(), clamp).active_tab, 0);
}

/// Tabs parked or dropped before the active one never move the focus off it;
/// when the active one goes, the next one kept takes its place.
#[test]
fn the_active_tab_keeps_the_focus_when_another_is_parked_or_dropped() {
    let on = |feed: &str, symbol: &str, bars: &str| {
        SavedTab::new(feed, symbol, DeclaredLayout::Flow, bars)
    };
    let (btc, eth) = (
        on("binance", "BTCUSDT", "tick:50"),
        on("binance", "ETHUSDT", "tick:50"),
    );
    let (parked, dropped) = (
        on("gone", "X", "tick:50"),
        on("binance", "BTCUSDT", "tick:0"),
    );
    for (name, tabs, active, focused) in [
        ("parked before", [&btc, &parked, &eth, &btc], 2, 1),
        ("dropped before", [&dropped, &btc, &eth, &btc], 1, 0),
        ("parked after", [&btc, &eth, &parked, &btc], 1, 1),
        ("itself parked", [&btc, &parked, &eth, &btc], 1, 1),
        ("itself parked, last", [&btc, &eth, &btc, &parked], 3, 2),
    ] {
        let mut workspace = sample();
        workspace.tabs = tabs.map(SavedTab::clone).to_vec();
        workspace.active_tab = active;
        let restored = restore(workspace, &catalogue(), clamp);
        assert_eq!(restored.tabs.len(), 3, "{name}");
        assert_eq!(restored.active_tab, focused, "{name}");
    }
}

/// A parked tab whose market the trader opened again stays in the file, unnamed,
/// and opens no second tab on it; without that tab it reopens.
#[test]
fn a_parked_tab_opens_no_second_tab_on_an_open_market() {
    let parked = SavedTab::new("binance", "ETHUSDT", DeclaredLayout::Flow, "tick:9");
    let mut workspace = sample();
    workspace.tabs = vec![SavedTab::new(
        "binance",
        "ETHUSDT",
        DeclaredLayout::Flow,
        "tick:50",
    )];
    workspace.parked = vec![parked.clone(), parked.clone()];
    let mut restored = restore(workspace, &catalogue(), clamp);
    assert_eq!(restored.tabs.len(), 1, "one tab on the market");
    assert_eq!(restored.parked.len(), 2, "nothing saved is lost");
    assert_eq!(parked_notice(&restored), None, "it waits for no feed");
    // A tab no control could produce opens nothing, so it shows no market.
    restored.tabs[0].flow_bars = "tick:0".to_owned();
    let restored = restore(restored, &catalogue(), clamp);
    assert_eq!(restored.tabs, [parked.clone(), parked], "both reopen");
}

#[test]
fn a_workspace_whose_every_market_is_stale_restores_as_nothing() {
    let mut workspace = sample();
    for tab in &mut workspace.tabs {
        tab.feed = "gone".to_owned();
    }
    let restored = restore(workspace, &catalogue(), clamp);
    assert!(restored.is_empty(), "the app then opens on its config");
    assert!(
        restored.first_market().is_none(),
        "and `main` has no market to spawn from the file"
    );
}

#[test]
fn autosave_switched_off_stays_off_across_a_restart() {
    let path = temp_path("autosave-off");
    let mut workspace = sample();
    workspace.save_on_exit = false;
    assert!(save(&path, &workspace).is_ok());
    assert!(
        !load(&path).save_on_exit,
        "the setting lives in the file it governs and must survive it"
    );
    let _ = std::fs::remove_file(&path);
}

#[test]
fn a_name_is_trimmed_collapsed_and_bounded() {
    assert_eq!(
        clean_workspace_name("  scalp  win "),
        Some("scalp win".into())
    );
    assert_eq!(
        clean_workspace_name("scalp\t\twin"),
        Some("scalp win".into())
    );
    assert_eq!(clean_workspace_name("   "), None);
    assert_eq!(clean_workspace_name(""), None);
    let long = "x".repeat(MAX_WORKSPACE_NAME + 20);
    assert_eq!(
        clean_workspace_name(&long).map(|name| name.chars().count()),
        Some(MAX_WORKSPACE_NAME),
        "a name wider than the menu is a name the trader cannot read back"
    );
}

#[test]
fn a_bookmark_goes_through_the_same_gate_as_the_startup_screen() {
    let mut workspace = sample();
    workspace.saved.push(NamedArrangement {
        name: "mixed".to_owned(),
        window: None,
        active_tab: 1,
        tabs: vec![
            SavedTab::new("gone", "BTCUSDT", DeclaredLayout::Flow, "tick:50"),
            SavedTab::new("binance", "ETHUSDT", DeclaredLayout::Flow, "tick:50"),
        ],
        parked: Vec::new(),
        chrome: None,
    });
    let restored = restore(workspace, &catalogue(), clamp);
    let entry = named(&restored, "mixed").expect("the bookmark survives");
    assert_eq!(entry.tabs.len(), 1, "its dead market is dropped too");
    assert_eq!(
        entry.active_tab, 0,
        "and its active index follows what survived"
    );
}

/// The tab one launch without its venue costs nothing: it waits in the file,
/// written back byte for byte, and reopens once the venue is configured again.
#[test]
fn a_tab_for_an_absent_feed_waits_in_the_file_and_returns_with_its_feed() {
    let path = temp_path("parked-round-trip");
    let mut workspace = sample();
    let waiting = SavedTab {
        split_fraction: Some(0.99),
        ..SavedTab::new("mt5", "WINZ26", DeclaredLayout::Flow, "tick:50")
    };
    workspace.tabs.insert(1, waiting.clone());
    workspace.active_tab = 2;

    let first = restore(workspace, &catalogue(), clamp);
    assert_eq!(first.tabs, sample().tabs, "the offered tabs are untouched");
    assert_eq!(
        first.parked,
        vec![waiting.clone()],
        "kept verbatim, unclamped"
    );
    assert_eq!(first.active_tab, 1, "the index still names a surviving tab");
    assert!(save(&path, &first).is_ok());
    let written = std::fs::read(&path).expect("written");
    assert!(save(&path, &restore(load(&path), &catalogue(), clamp)).is_ok());
    assert_eq!(
        std::fs::read(&path).expect("rewritten"),
        written,
        "a second launch without the venue rewrites the same bytes"
    );

    let mut with_mt5 = catalogue();
    with_mt5.feeds.push(crate::config::FeedConfig::new(
        "mt5",
        "MT5",
        crate::config::ProviderKind::Binance,
        &["WINZ26"],
    ));
    let back = restore(load(&path), &with_mt5, clamp);
    assert!(
        back.parked.is_empty(),
        "nothing waits once the venue is back"
    );
    assert_eq!(back.tabs.len(), 3);
    assert_eq!(
        back.tabs[2].symbol, "WINZ26",
        "it reopens at the strip's end"
    );
    assert_eq!(
        back.tabs[2].split_fraction,
        Some(clamp(0.99)),
        "and through the same gate as every open tab"
    );
    let _ = std::fs::remove_file(&path);
}

#[test]
fn a_bookmark_waiting_only_on_absent_markets_is_kept() {
    let mut workspace = sample();
    let gone = SavedTab::new("gone", "BTCUSDT", DeclaredLayout::Flow, "tick:50");
    workspace.saved.push(NamedArrangement {
        name: "all-gone".to_owned(),
        window: None,
        active_tab: 0,
        tabs: vec![gone.clone()],
        parked: Vec::new(),
        chrome: None,
    });
    let restored = restore(workspace, &catalogue(), clamp);
    let entry = named(&restored, "all-gone").expect("the bookmark survives");
    assert!(entry.tabs.is_empty());
    assert_eq!(entry.parked, vec![gone], "its tab waits for the venue");
}

#[test]
fn a_bookmark_with_nothing_left_to_open_is_forgotten() {
    let mut workspace = sample();
    workspace.saved.push(NamedArrangement {
        name: "unbuildable".to_owned(),
        window: None,
        active_tab: 0,
        tabs: vec![SavedTab::new(
            "binance",
            "BTCUSDT",
            DeclaredLayout::Flow,
            "tick:0",
        )],
        parked: Vec::new(),
        chrome: None,
    });
    let restored = restore(workspace, &catalogue(), clamp);
    assert!(
        named(&restored, "unbuildable").is_none(),
        "every name in the menu has to open something"
    );
}

#[test]
fn the_notice_counts_waiting_tabs_per_feed_across_bookmarks() {
    let mut workspace = sample();
    assert_eq!(parked_notice(&workspace), None, "silent when nothing waits");
    let tab = |feed: &str| SavedTab::new(feed, "X", DeclaredLayout::Flow, "tick:50");
    workspace.parked = vec![tab("mt5"), tab("hyperliquid")];
    workspace.saved.push(NamedArrangement {
        name: "b3".to_owned(),
        window: None,
        active_tab: 0,
        tabs: Vec::new(),
        parked: vec![tab("mt5")],
        chrome: None,
    });
    assert_eq!(
        parked_notice(&workspace).as_deref(),
        Some("1 tab waiting for hyperliquid, 2 tabs waiting for mt5")
    );
}

/// Named workspaces arrived after the format shipped, so a file written
/// without them still has to load — the field defaults rather than the
/// version bumping.
#[test]
fn a_file_written_before_bookmarks_existed_still_loads() {
    let path = temp_path("no-bookmarks");
    std::fs::write(
        &path,
        "version = 1\nsave_on_exit = true\nactive_tab = 0\n\n\
             [[tabs]]\nfeed = \"binance\"\nsymbol = \"BTCUSDT\"\n\
             layout = \"flow\"\nflow_bars = \"tick:50\"\n",
    )
    .unwrap();
    let loaded = load(&path);
    assert_eq!(loaded.tabs.len(), 1, "the arrangement still reads");
    assert!(loaded.saved.is_empty(), "and it simply has no bookmarks");
    assert!(loaded.parked.is_empty(), "nor parked tabs");
    let _ = std::fs::remove_file(&path);
}

/// Same rule for the popup position: a chrome section written before the
/// field existed describes a cockpit whose owner never dragged the popup,
/// and reading their silence as anything but "place it yourself" would
/// park the window at a pixel they never chose.
#[test]
fn a_chrome_written_before_the_popup_position_still_loads() {
    let path = temp_path("no-popup-position");
    std::fs::write(
        &path,
        "version = 1\nsave_on_exit = true\nactive_tab = 0\n\n\
             [[tabs]]\nfeed = \"binance\"\nsymbol = \"BTCUSDT\"\n\
             layout = \"flow\"\nflow_bars = \"tick:50\"\n\n\
             [chrome]\ntimezone_minutes = 0\ndock_visible = true\n\
             rail_visible = true\nrail_dock = \"left\"\nperf_readings = false\n",
    )
    .unwrap();
    let chrome = load(&path).chrome.expect("the chrome still reads");
    assert_eq!(
        chrome.inspector_position, None,
        "no remembered position means automatic placement, as before"
    );
    let _ = std::fs::remove_file(&path);
}

#[test]
fn forgetting_a_workspace_that_was_never_saved_succeeds() {
    assert!(forget(&temp_path("absent")));
}

#[test]
fn forgetting_removes_the_file() {
    let path = temp_path("forget");
    assert!(save(&path, &sample()).is_ok());
    assert!(forget(&path));
    assert!(load(&path).is_empty());
}

#[test]
fn a_missing_workspace_opens_on_defaults_with_saving_off() {
    let workspace = load(&temp_path("never-written"));
    assert_eq!(workspace, Workspace::default());
    assert!(workspace.is_empty());
    assert!(!workspace.save_on_exit);
    assert!(!workspace.auto_save);
}

#[test]
fn an_unusable_workspace_is_set_aside_before_the_next_save() {
    let path = temp_path("unusable");
    versioned_store::fixture::assert_kept_through_a_save(
        &path,
        |path| assert_eq!(load(path), Workspace::default()),
        |path| assert!(save(path, &Workspace::default()).is_ok()),
    );
    let notice = set_aside_notice(&path).expect("a notice");
    assert!(notice.starts_with("Workspace not restored:"), "{notice}");
}

#[test]
fn a_workspace_that_could_not_be_set_aside_is_never_saved_or_forgotten() {
    let path = temp_path("stuck");
    std::fs::write(&path, versioned_store::fixture::CORRUPT).unwrap();
    let opened = versioned_store::open_with(&path, "Workspace", parse, |_, _| {
        Err(std::io::Error::other("denied"))
    });
    assert_eq!(opened, versioned_store::Opened::Refused);
    assert!(
        save(&path, &Workspace::default()).is_err(),
        "the save is refused"
    );
    assert!(!forget(&path), "deleting is a write too");
    assert_eq!(
        std::fs::read(&path).unwrap(),
        versioned_store::fixture::CORRUPT,
        "untouched"
    );
}

/// The workspaces file reads "cvd.pine" as "cvd.js"; every recipe a tab holds
/// is compared with it, so each place one can sit reads the same way.
#[test]
fn every_held_recipe_reads_a_retired_script_under_its_name_of_today() {
    use quantick_workspace::indicator_document::{SavedIndicator, SavedKind};
    use quantick_workspace::workspace_recipe::WorkspaceRecipe;
    let holding = |name: &str| {
        let kind = SavedKind::Script {
            name: name.to_owned(),
        };
        let cvd = SavedIndicator {
            kind,
            hidden: false,
            mouse_vertical_line: false,
            inputs: Vec::new(),
            plot_styles: Vec::new(),
        };
        let recipe = WorkspaceRecipe::new_tab_arrangement(DeclaredLayout::Flow, &[cvd]);
        let tab = SavedTab {
            workspace_copy: Some(recipe.clone()),
            workspace_settled: Some(recipe.clone()),
            workspace_parked: [("Scalp".to_owned(), recipe)].into(),
            ..SavedTab::new("sim", "SIMX", DeclaredLayout::Flow, "tick:50")
        };
        let mut desk = sample();
        desk.tabs = vec![tab.clone()];
        desk.parked = vec![tab.clone()];
        desk.saved = vec![NamedArrangement {
            name: "Morning".to_owned(),
            window: None,
            active_tab: 0,
            tabs: vec![tab.clone()],
            parked: vec![tab],
            chrome: None,
        }];
        desk
    };
    let path = temp_path("retired-script");
    assert!(save(&path, &holding("cvd.pine")).is_ok());
    let (read, today) = (load(&path), holding("cvd.js"));
    assert_eq!(read.tabs, today.tabs);
    assert_eq!(read.parked, today.parked);
    assert_eq!(read.saved, today.saved);
}
