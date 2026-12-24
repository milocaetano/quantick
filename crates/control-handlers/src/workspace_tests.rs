//! The workspace projection over a fake window: which tab and pane read as
//! active, visible and focused, where a tab sits among the market windows,
//! and how the history reach reads in both vocabularies.
use super::*;
use crate::scratch::ScratchDir;
use crate::tabs::TabDirectory;
use quantick_control_wire::workspace::MarketWindowSnapshot;
use quantick_stores::config::AppConfig;

/// One tab's canvas as plain fields a test sets; its panes are the flow
/// chart and one context chart.
struct FakeTab {
    feed_id: &'static str,
    focused_index: usize,
    /// Whether the layout draws the context chart.
    context_drawn: bool,
    split_fraction: f32,
    folds: (bool, bool),
    paging: bool,
}

fn tab(feed_id: &'static str) -> FakeTab {
    FakeTab {
        feed_id,
        focused_index: 0,
        context_drawn: true,
        split_fraction: 0.5,
        folds: (false, false),
        paging: false,
    }
}

impl WorkspaceScopeTab for FakeTab {
    fn workspace_reading(&self) -> WorkspaceTabReading<'_> {
        WorkspaceTabReading {
            label: "BTCUSDT",
            feed_id: self.feed_id,
            symbol: "BTCUSDT",
            layout: CanvasLayoutDto::TimeAndFlow,
            focused_side: [PaneSideDto::Flow, PaneSideDto::Time][self.focused_index],
            focused_index: self.focused_index,
            split_fraction: self.split_fraction,
            folds: self.folds,
            context_toggle: None,
            canvas: CanvasView {
                preset_id: None,
                panes: Vec::new(),
                floating: Vec::new(),
                seams: Vec::new(),
            },
        }
    }
    fn visit_panes(&self, visit: &mut dyn FnMut(&mut dyn Iterator<Item = WorkspacePaneRead>)) {
        let pane = |index: usize, side, drawn| WorkspacePaneRead {
            pane_id: 10 + index as u64,
            side,
            index,
            drawn,
            collapsed: index == 1 && self.folds.0,
        };
        visit(
            &mut [
                pane(0, PaneSideDto::Flow, true),
                pane(1, PaneSideDto::Time, self.context_drawn),
            ]
            .into_iter(),
        );
    }
    fn history_reach_running(&self) -> bool {
        self.paging
    }
}

/// The window's own readings, and its tabs lent with ids from 1.
struct FakeWindow {
    tabs: Vec<FakeTab>,
    active: usize,
    windows: WindowsSnapshot,
    history: HistorySettings,
    book: WorkspaceBookStore,
    config: AppConfig,
    _dir: ScratchDir,
}

fn window(tabs: Vec<FakeTab>, active: usize) -> FakeWindow {
    let dir = ScratchDir::new("workspace-scope");
    FakeWindow {
        tabs,
        active,
        windows: WindowsSnapshot::default(),
        history: HistorySettings {
            progressive_history: true,
            history_reach: HistoryReach::Hours(4),
            history_reach_span_minutes: 900,
            venue_lead_in: true,
        },
        book: WorkspaceBookStore::open_at(dir.join("workspaces.json")),
        config: crate::test_support::fake_config(&[("venue", &["BTCUSDT"], &[])]),
        _dir: dir,
    }
}

impl WorkspaceScopePort for FakeWindow {
    fn workspace_window(&self) -> WorkspaceWindowReading<'_> {
        WorkspaceWindowReading {
            windows: self.windows.clone(),
            timezone: TzOffset::new(-180),
            save_on_exit: true,
            performance_readings_visible: false,
            history: &self.history,
            replay_day_before: false,
            book: &self.book,
            layouts: Vec::new(),
        }
    }
    fn pane_layout_id(&self, tab_id: u64, index: usize) -> u64 {
        tab_id * 100 + index as u64
    }
}

impl TabDirectory for FakeWindow {
    fn active_tab_index(&self) -> usize {
        self.active
    }
    fn tab_position(&self, tab_id: u64) -> Option<usize> {
        let index = usize::try_from(tab_id.checked_sub(1)?).ok()?;
        (index < self.tabs.len()).then_some(index)
    }
    fn tab_id_at(&self, index: usize) -> u64 {
        index as u64 + 1
    }
}

impl OpenTabs for FakeWindow {
    type Tab = FakeTab;
    type Workspace = Self;
    fn workspace_reads(&self) -> &Self {
        self
    }
    fn tab_count(&self) -> usize {
        self.tabs.len()
    }
    fn open_tab(&self, index: usize) -> Option<&FakeTab> {
        self.tabs.get(index)
    }
    fn config(&self) -> &AppConfig {
        &self.config
    }
    fn rail_magnet(&self) -> bool {
        false
    }
}

#[test]
fn only_the_active_tab_shows_visible_and_focused_panes() {
    let mut second = tab("venue");
    (second.focused_index, second.context_drawn) = (1, false);
    let snapshot = snapshot(&window(vec![tab("venue"), second], 1));
    assert_eq!(
        (
            snapshot.active_tab_index.get(),
            snapshot.active_tab_id.get()
        ),
        (1, 2)
    );
    let flags = |tab: &WorkspaceTab| -> Vec<(u64, bool, bool, u64)> {
        let pane = |pane: &WorkspacePane| {
            (
                pane.pane_index.get(),
                pane.visible,
                pane.focused,
                pane.layout_id.get(),
            )
        };
        tab.panes.iter().map(pane).collect()
    };
    assert_eq!(
        flags(&snapshot.tabs[0]),
        [(0, false, false, 100), (1, false, false, 101)],
        "a background tab draws nothing and holds no focus"
    );
    assert_eq!(
        flags(&snapshot.tabs[1]),
        [(0, true, false, 200), (1, false, true, 201)],
        "the active tab shows what its layout draws and focuses one pane"
    );
    assert_eq!(snapshot.tabs[1].focused_pane, PaneSideDto::Time);
    assert!(snapshot.tabs[1].active && !snapshot.tabs[0].active);
}

#[test]
fn the_history_reach_reads_in_the_v1_vocabulary_and_as_its_target() {
    let rows = [
        (HistoryReach::Hours(4), "span", "hours:4", 240),
        (
            HistoryReach::Sessions(1),
            "previous-session",
            "sessions:1",
            900,
        ),
        (HistoryReach::Sessions(3), "", "sessions:3", 900),
    ];
    for (reach, legacy, target, span) in rows {
        let mut fake = window(vec![tab("venue")], 0);
        fake.history.history_reach = reach;
        let snapshot = snapshot(&fake);
        assert_eq!(
            (
                snapshot.history_reach.as_str(),
                snapshot.history_target.as_str(),
                snapshot.history_reach_span_minutes.get()
            ),
            (legacy, target, span),
            "{reach:?}"
        );
    }
}

#[test]
fn the_history_flags_read_from_the_window_settings() {
    for (progressive, lead_in) in [(true, false), (false, true)] {
        let mut fake = window(vec![tab("venue")], 0);
        (fake.history.progressive_history, fake.history.venue_lead_in) = (progressive, lead_in);
        let snapshot = snapshot(&fake);
        assert_eq!(
            (snapshot.progressive_venue_history, snapshot.venue_lead_in),
            (progressive, lead_in),
            "progressive {progressive}, lead-in {lead_in}"
        );
    }
}

#[test]
fn the_reach_runs_on_the_active_tab_only() {
    let mut paging = tab("venue");
    paging.paging = true;
    assert!(!snapshot(&window(vec![paging, tab("venue")], 1)).history_reach_running);
    let mut paging = tab("venue");
    paging.paging = true;
    assert!(snapshot(&window(vec![tab("venue"), paging], 1)).history_reach_running);
}

#[test]
fn a_tab_reads_its_place_among_the_market_windows() {
    let mut fake = window(vec![tab("venue"), tab("venue")], 0);
    fake.windows.focused_window_id = Some(WireU64::new(7));
    fake.windows.windows = vec![MarketWindowSnapshot {
        window_id: WireU64::new(7),
        ordered_tab_ids: vec![WireU64::new(1), WireU64::new(2)],
        selected_tab_id: WireU64::new(2),
        omitted_tabs: WireU64::new(0),
        observed: None,
    }];
    let snapshot = snapshot(&fake);
    let place = |tab: &WorkspaceTab| {
        (
            tab.window_id.map(WireU64::get),
            tab.window_index.map(WireU64::get),
            tab.selected_in_window,
        )
    };
    assert_eq!(place(&snapshot.tabs[0]), (Some(7), Some(0), false));
    assert_eq!(place(&snapshot.tabs[1]), (Some(7), Some(1), true));
    assert_eq!(snapshot.focused_window_id, Some(WireU64::new(7)));
    assert_eq!(snapshot.windows.len(), 1);
}

#[test]
fn a_window_with_no_tab_reads_tab_id_zero() {
    let snapshot = snapshot(&window(Vec::new(), 0));
    assert_eq!(snapshot.active_tab_id.get(), 0);
    assert!(snapshot.tabs.is_empty() && !snapshot.history_reach_running);
}

/// The frozen v1 fields keep their exact wire text: the legacy reach token,
/// the two folds and the six-place split fraction, beside the book's
/// workspace row and the venue the config names.
#[test]
fn the_frozen_v1_fields_serialize_unchanged() {
    let mut folded = tab("venue");
    (folded.split_fraction, folded.folds) = (1.0 / 3.0, (true, false));
    let snapshot = snapshot(&window(vec![folded], 0));
    let json = serde_json::to_value(&snapshot).expect("the snapshot serializes");
    assert_eq!(json["history_reach"], "span");
    assert_eq!(json["timezone_label"], "UTC-03:00");
    let row = &json["tabs"][0];
    assert_eq!(
        (
            &row["split_fraction"],
            &row["context_collapsed"],
            &row["flow_collapsed"]
        ),
        (
            &serde_json::json!("0.333333"),
            &serde_json::json!(true),
            &serde_json::json!(false)
        )
    );
    assert_eq!(
        (&row["workspace"], &row["modified"]),
        (&serde_json::json!("Default"), &serde_json::json!(false))
    );
    assert_eq!(row["venue"], "venue");
    assert_eq!(row["panes"][1]["collapsed"], true);
}
