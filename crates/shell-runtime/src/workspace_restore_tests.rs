#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! The workspace restore over session tabs on the test shell, its chrome the
//! arrangement adapter tests' recording fake and its feeds a fake spawn that
//! counts what it was asked to start.

use quantick_chart::state::BarConfiguration;
use quantick_chart_interaction::pane::PaneSide;
use quantick_chart_interaction::viewport::{DEFAULT_PX_PER_BAR, FLOW_OPENING_PX_PER_BAR};
use quantick_engine::bar_registry::definitions::{DOLLAR, TICK};
use quantick_engine::civil::TzOffset;
use quantick_session::tab::test_support::FakePort;
use quantick_stores::config::{AppConfig, DeclaredLayout, ProviderKind};
use quantick_stores::ui_state;
use quantick_workspace::arrangement_document::{
    SavedChrome, SavedDockTab, SavedFocus, SavedRailDock, SavedTab,
};
use quantick_workspace::canvas_layout::{CanvasLayout, PaneIdAllocator};
use quantick_workspace::dock::DockTab;
use quantick_workspace::workspace_document::Workspace;

use crate::arrangement_adapter::arrangement_adapter_tests::Desk;

/// Every feed the restore asked the shell to start, as `feed/symbol`.
type Spawned = Vec<String>;

fn spawn_into(
    spawned: &mut Spawned,
) -> impl FnMut(&AppConfig, ProviderKind, &str, &str) -> FakePort + '_ {
    |_, provider, feed, symbol| {
        assert_eq!(provider, ProviderKind::Binance, "the config's provider");
        spawned.push(format!("{feed}/{symbol}"));
        FakePort::default()
    }
}

fn tab(symbol: &str, bars: &str) -> SavedTab {
    SavedTab::new("binance", symbol, DeclaredLayout::Flow, bars)
}

/// `tabs` as a startup file, filtered against the live config as launch does.
fn file(desk: &Desk, tabs: Vec<SavedTab>, active: usize) -> Workspace {
    let workspace = Workspace::new(true, None, active, tabs, None);
    ui_state::restore(workspace, &desk.config, |f| f)
}

impl Desk {
    fn restore(&mut self, workspace: Workspace) -> Spawned {
        let mut spawned = Spawned::new();
        (self.adapter()).restore_workspace(workspace, spawn_into(&mut spawned));
        spawned
    }
    fn symbols(&self) -> Vec<&str> {
        self.tabs
            .iter()
            .map(|tab| tab.core.symbol.as_str())
            .collect()
    }
}

/// Opening a workspace *replaces* the tab strip rather than growing it.
///
/// Mid-session tab zero is whatever the trader was looking at, so adopting it
/// would leave one market carrying another's name — and every other saved tab
/// would be opened on top of the ones already there, multiplying the strip and
/// the live feeds with it.
#[test]
fn opening_a_workspace_replaces_the_tab_strip_instead_of_growing_it() {
    let mut desk = Desk::new();
    desk.adopt("OTHERUSDT", None);
    assert_eq!(desk.tabs.len(), 2, "the trader has two markets open");
    let saved = file(&desk, vec![tab("TESTUSDT", "tick:50")], 0);
    desk.restore(saved);
    assert_eq!(desk.symbols(), ["TESTUSDT"], "the workspace's strip only");
    assert_eq!(desk.tabs.active_index(), 0);
}

/// The saved tabs open in order, each new one on a feed the shell starts, and
/// the focus lands on the tab the file had active.
#[test]
fn saved_tabs_open_in_order_on_spawned_feeds_with_the_saved_focus() {
    let mut desk = Desk::new();
    let tabs = vec![tab("TESTUSDT", "tick:50"), tab("ETHUSDT", "tick:9")];
    let saved = file(&desk, tabs, 1);
    let spawned = desk.restore(saved);
    assert_eq!(desk.symbols(), ["TESTUSDT", "ETHUSDT"]);
    assert_eq!(
        spawned,
        ["binance/ETHUSDT"],
        "tab zero is adopted, not respawned"
    );
    assert_eq!(desk.tabs.active_index(), 1, "the focus the file saved");
    let flow = &desk.tabs[1].flow_pane;
    assert_eq!(flow.series.state.spec(), &TICK.of(9));
}

/// The bar selectors read the pane's own fields, so a restored rule moves the
/// selector that edits it.
#[test]
fn a_restored_bar_rule_moves_the_selector_that_edits_it() {
    let mut desk = Desk::new();
    desk.restore(Workspace::new(
        true,
        None,
        0,
        vec![tab("TESTUSDT", "tick:377")],
        None,
    ));
    let pane = &desk.tabs[0].flow_pane;
    assert_eq!(pane.series.state.spec(), &TICK.of(377));
    let rule: BarConfiguration = TICK.of(377);
    assert_eq!(pane.spec.retained("tick"), &rule, "the selector moved");
    assert_eq!(pane.spec.selected_id(), "tick");
}

/// A tab whose venue the config lacks is parked, said out loud and kept for
/// the next save; no feed is started for it.
#[test]
fn parked_tabs_are_announced_kept_and_never_spawned() {
    let mut desk = Desk::new();
    let waiting = SavedTab::new("absent-venue", "WINZ26", DeclaredLayout::Flow, "tick:50");
    let saved = file(&desk, vec![waiting.clone()], 0);
    let spawned = desk.restore(saved);
    assert!(spawned.is_empty());
    assert_eq!(desk.chrome.notes, ["1 tab waiting for absent-venue"]);
    assert_eq!(desk.workspace.files.session().parked(), [waiting]);
}

/// Stars come back only when the file names some: an empty list is silence,
/// not an order to empty the rail.
#[test]
fn a_file_with_no_stars_leaves_the_rail_alone() {
    let mut desk = Desk::new();
    desk.restore(Workspace::new(true, None, 0, Vec::new(), None));
    assert_eq!(desk.chrome.favorites, None, "silence is not an instruction");
    let mut starred = Workspace::new(true, None, 0, Vec::new(), None);
    starred.favorite_tools = vec!["measure".to_owned()];
    desk.restore(starred);
    assert_eq!(desk.chrome.favorites, Some(vec!["measure".to_owned()]));
}

/// The recent list is checked against the disk as the file is adopted.
#[test]
fn the_recent_list_is_checked_against_the_disk() {
    let mut desk = Desk::new();
    let there = desk
        .workspace
        .files
        .ui_state_path()
        .with_file_name("there.qws.toml");
    std::fs::write(&there, "").unwrap();
    let gone = there.with_file_name("gone.qws.toml");
    let mut saved = Workspace::new(true, None, 0, Vec::new(), None);
    saved.recent_workspaces = [&there, &gone].map(|p| p.display().to_string()).to_vec();
    desk.restore(saved);
    assert_eq!(desk.workspace.files.recent_on_disk(), [there]);
}

/// A restored tab puts its canvas, focus, bar rule and roll arming back, and
/// the chrome reaches the window's surfaces.
#[test]
fn a_restored_workspace_puts_the_tab_and_chrome_back() {
    let mut desk = Desk::new();
    let spacing = desk.tabs[0].flow_pane.model.viewport.px_per_bar();
    assert_eq!(
        spacing, FLOW_OPENING_PX_PER_BAR,
        "a new flow pane's spacing"
    );
    let saved = SavedTab {
        split_fraction: Some(0.4),
        focus: Some(SavedFocus::Flow),
        time_bars: Some("time:5m".to_owned()),
        ..SavedTab::new(
            "binance",
            "TESTUSDT",
            DeclaredLayout::TimeAndFlow,
            "dollar:250000",
        )
    };
    let chrome = SavedChrome {
        dock_tab: Some(SavedDockTab::Trades),
        inspector_position: Some([260.0, 480.0]),
        ..SavedChrome::new(330, false, false, SavedRailDock::Bottom, false)
    };
    desk.restore(Workspace::new(true, None, 0, vec![saved], Some(chrome)));
    let tab = &desk.tabs[0];
    assert_eq!(tab.canvas.layout, CanvasLayout::TimeAndFlow);
    assert!((tab.canvas.split_fraction - 0.4).abs() < f32::EPSILON);
    assert_eq!(tab.focused_side(), PaneSide::Flow, "the saved focus");
    assert_eq!(
        tab.flow_pane.model.viewport.px_per_bar(),
        DEFAULT_PX_PER_BAR
    );
    let dollars = DOLLAR.of(rust_decimal::Decimal::from(250_000));
    assert_eq!(tab.flow_pane.series.state.spec(), &dollars);
    assert!(tab.link.auto_roll.armed_for("TESTUSDT"));
    assert_eq!(desk.tz, TzOffset::new(330));
    assert_eq!(desk.chrome.dock, Some((false, Some(DockTab::Trades))));
    assert_eq!(desk.chrome.inspector, Some(Some([260.0, 480.0])));
}

/// Saved, read back and restored, each context chart stands on the bar rule
/// the file names, whatever its kind, and the stack keeps its folds.
#[test]
fn a_saved_desk_reopens_each_context_chart_on_its_own_bar_rule() {
    type Rules = &'static [&'static str];
    let rows: [(&str, Rules, Option<&str>, [&str; 2]); 5] = [
        (
            "tick and Renko",
            &["tick:1000", "renko:20"],
            Some("tick:1000"),
            ["tick:1000", "renko:20"],
        ),
        (
            "an interval over a volume rule",
            &["time:5m", "volume:500"],
            Some("time:5m"),
            ["time:5m", "volume:500"],
        ),
        (
            "intervals",
            &["time:1m", "time:15m"],
            Some("time:1m"),
            ["time:1m", "time:15m"],
        ),
        (
            "a rule that does not parse",
            &["nonsense:1", "tick:1000"],
            None,
            ["time:1m", "tick:1000"],
        ),
        (
            "a file from before the stack",
            &[],
            Some("time:5m"),
            ["time:5m", "time:5m"],
        ),
    ];
    for (row, context, top, shown) in rows {
        let mut desk = Desk::new();
        let saved = SavedTab {
            context_bars: context.iter().map(|rule| (*rule).to_owned()).collect(),
            time_bars: top.map(str::to_owned),
            context_heights: vec![0.4, 0.6],
            context_panes_collapsed: vec![true, false],
            ..SavedTab::new(
                "binance",
                "TESTUSDT",
                DeclaredLayout::TimeTimeAndFlow,
                "tick:5000",
            )
        };
        let path = desk.workspace.files.ui_state_path().to_path_buf();
        ui_state::save(&path, &Workspace::new(true, None, 0, vec![saved], None)).unwrap();
        let read = ui_state::restore(ui_state::load(&path), &desk.config, |f| f);
        desk.restore(read);
        let tab = desk.tabs.runtime_mut(0);
        for _ in 0..2 {
            let (style, mut ids) = (Default::default(), PaneIdAllocator::new());
            tab.apply_pending_layout(0, &desk.config, &style, &mut ids);
        }
        let rules: Vec<String> = (tab.time_panes.iter())
            .map(|pane| pane.series.state.spec().to_config_string())
            .collect();
        assert_eq!(rules, shown, "{row}");
        for pane in &tab.time_panes {
            assert_eq!(&pane.spec.spec(), pane.series.state.spec(), "{row}");
        }
        assert_eq!(
            tab.canvas.context_collapsed_slots(),
            [true, false],
            "{row}: the folds"
        );
    }
}

/// A market the config does not have opens nothing and starts no feed.
#[test]
fn an_unknown_feed_opens_nothing_and_starts_no_feed() {
    let mut desk = Desk::new();
    let mut spawned = Spawned::new();
    let (feed, symbol) = ("absent-venue".to_owned(), "WINZ26".to_owned());
    (desk.adapter()).open_market(feed, symbol, None, None, spawn_into(&mut spawned));
    assert!(spawned.is_empty());
    assert_eq!(desk.tabs.len(), 1);
}

/// A plan the strip has moved on from opens nothing and starts no feed: the
/// refusal comes before the spawn, so no feed is left running for a tab that
/// never arrives.
#[test]
fn a_stale_plan_opens_nothing_and_spawns_nothing() {
    let mut desk = Desk::new();
    let plan = desk.tabs.plan_open();
    desk.adopt("OTHERUSDT", None);
    let before = desk.symbols().len();
    let mut spawned = Spawned::new();
    desk.adapter().open_market(
        "binance".into(),
        "ETHUSDT".into(),
        None,
        Some(plan),
        spawn_into(&mut spawned),
    );
    assert!(
        spawned.is_empty(),
        "no feed for a refused plan: {spawned:?}"
    );
    assert_eq!(desk.symbols().len(), before, "no tab either");
}

/// Two tabs on one market are allowed - two views of one book - and each
/// still gets its own tab id, its own pane and its own engine.
#[test]
fn the_same_market_can_be_open_twice_with_separate_engines() {
    let mut desk = Desk::new();
    let mut spawned = Spawned::new();
    desk.adapter().open_market(
        "binance".into(),
        "TESTUSDT".into(),
        None,
        None,
        spawn_into(&mut spawned),
    );
    assert_eq!(spawned, ["binance/TESTUSDT"]);
    assert_eq!(desk.tabs.len(), 2);
    assert_eq!(desk.tabs[0].core.symbol, desk.tabs[1].core.symbol);
    assert_ne!(desk.tabs.id_at(0), desk.tabs.id_at(1));
    assert_ne!(desk.tabs[0].flow_pane.id, desk.tabs[1].flow_pane.id);
    // Separate engines: what one holds says nothing about the other.
    let print = quantick_engine::Trade {
        agg_id: 1,
        timestamp_ms: 1_000,
        price: rust_decimal::Decimal::ONE,
        quantity: rust_decimal::Decimal::ONE,
        side: quantick_engine::Side::Buy,
    };
    desk.tabs.runtime_mut(0).flow_pane.ingest_live_trade(&print);
    assert!(desk.tabs[0].flow_pane.series.state.partial().is_some());
    assert!(desk.tabs[1].flow_pane.series.state.partial().is_none());
}

/// A desk saved with a tab in a window of its own reopens it there.
#[test]
fn a_saved_detached_tab_reopens_in_its_own_window() {
    let mut desk = Desk::new();
    let mut detached = tab("ETHUSDT", "tick:9");
    detached.window = Some(1);
    let saved = file(&desk, vec![tab("TESTUSDT", "tick:50"), detached], 0);
    desk.restore(saved);
    assert_eq!(desk.tabs.windows().windows().len(), 2);
    assert_eq!(desk.tabs.active_index(), 0);
}
