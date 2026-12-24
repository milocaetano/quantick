use super::*;
use quantick_workspace::arrangement_document::SavedFocus;

/// A workspace written before the canvas could stack context charts.
///
/// Checked in as text rather than built from today's structs, which is the
/// whole point: a fixture built from `SavedTab` would gain every new field
/// the moment one is added, and would go on passing while a real file from
/// last release stopped opening. This is what a trader's own
/// `ui-state.toml` looked like, keys and all.
const V1_WORKSPACE: &str = r#"
version = 1
active_tab = 0
timezone_offset_minutes = -180
save_on_exit = true

[[tabs]]
feed = "binance"
symbol = "BTCUSDT"
layout = "time+flow"
split_fraction = 0.35
focus = "time"
flow_bars = "tick:50"
time_bars = "time:60000"
"#;

/// The v1 step: the startup chrome's stars move up unless the file already
/// has its own, which win (an unstarred tool must not come back), and a
/// bookmark's copy is dropped. The whole-file golden is
/// `tests/fixtures/versions/ui-state-v1.toml`.
#[test]
fn the_v1_step_lifts_the_startup_stars_unless_the_file_has_its_own() {
    const CHROME: &str = "timezone_minutes = 0\ndock_visible = true\nrail_visible = true\n\
                              rail_dock = \"left\"\nperf_readings = false\n";
    // (row, v1 file, the starred tools it opens on)
    for (row, text, expected) in [
        (
            "chrome only",
            format!("version = 1\n[chrome]\n{CHROME}favorite_tools = [\"measure\"]\n"),
            vec!["measure"],
        ),
        (
            "top level wins",
            format!(
                "version = 1\nfavorite_tools = [\"measure\"]\n[chrome]\n{CHROME}\
                     favorite_tools = [\"parallel-channel\"]\n"
            ),
            vec!["measure"],
        ),
        (
            "a bookmark's copy is not lifted",
            format!(
                "version = 1\n[[saved]]\nname = \"scalp\"\nactive_tab = 0\ntabs = []\n\
                     [saved.chrome]\n{CHROME}favorite_tools = [\"measure\"]\n"
            ),
            vec![],
        ),
    ] {
        let workspace = parse(&text).unwrap_or_else(|error| panic!("{row}: {error}"));
        assert_eq!(workspace.favorite_tools, expected, "{row}");
        let written = toml::to_string(&workspace).unwrap();
        assert!(
            written.matches("favorite_tools").count() <= 1,
            "{row}: one answer in the file: {written}"
        );
    }
}

/// The migration guarantee: an old file opens, and every field the canvas
/// has learned since defaults to what that file meant.
#[test]
fn a_workspace_with_no_context_keys_still_opens() {
    let workspace: Workspace = parse(V1_WORKSPACE).expect("a v1 workspace must still open");
    assert_eq!(
        workspace.format_version(),
        FORMAT_VERSION,
        "migrated to this build's format"
    );
    assert_eq!(workspace.tabs.len(), 1);

    let tab = &workspace.tabs[0];
    assert_eq!(tab.feed, "binance");
    assert_eq!(tab.symbol, "BTCUSDT");
    assert_eq!(
        tab.layout,
        DeclaredLayout::TimeAndFlow,
        "the layout it was saved with"
    );
    assert_eq!(tab.split_fraction, Some(0.35));
    assert_eq!(
        tab.focus,
        Some(SavedFocus::Time),
        "the pane the chrome spoke for"
    );
    assert_eq!(tab.flow_bars, "tick:50");
    assert_eq!(tab.time_bars.as_deref(), Some("time:60000"));

    // The field the rail added. A file written before it existed is a
    // workspace whose column was open — not an unreadable one, and not one
    // that opens with its charts put away.
    assert!(
        !tab.context_collapsed,
        "an old workspace must not open with its context column collapsed"
    );
}

/// The vocabulary grew; the old names still mean what they meant. A file
/// naming a layout this build has since added a sibling to must not start
/// resolving to the sibling.
#[test]
fn the_layout_names_a_v1_file_uses_still_resolve_to_the_same_layouts() {
    for (name, expected) in [
        ("flow", DeclaredLayout::Flow),
        ("time", DeclaredLayout::Time),
        ("time+flow", DeclaredLayout::TimeAndFlow),
    ] {
        assert_eq!(
            DeclaredLayout::parse(name),
            Some(expected),
            "the v1 name {name} changed meaning"
        );
    }
}

/// A workspace this build writes must read back as itself, collapse
/// included — the other half of the same promise.
#[test]
fn a_collapsed_column_survives_a_round_trip() {
    let mut workspace = sample_workspace();
    workspace.tabs[0].context_collapsed = true;
    workspace.tabs[0].split_fraction = Some(0.42);

    let text = toml::to_string(&workspace).expect("a workspace serialises");
    let restored: Workspace = toml::from_str(&text).expect("and reads back");
    assert!(restored.tabs[0].context_collapsed);
    assert_eq!(
        restored.tabs[0].split_fraction,
        Some(0.42),
        "the width the column springs back to went missing"
    );
}

fn sample_workspace() -> Workspace {
    let mut workspace = Workspace::default();
    workspace.tabs = vec![SavedTab {
        split_fraction: Some(0.35),
        ..SavedTab::new("binance", "BTCUSDT", DeclaredLayout::TimeAndFlow, "tick:50")
    }];
    workspace
}
