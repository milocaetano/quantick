//! Stable saved arrangement vocabulary; runtime conversion stays in the app.
use crate::orderflow_panel::{AssetFolds, OrderFlowPanel, PanelSection};
pub use crate::workspace_recipe::DeclaredLayout;
use crate::workspace_recipe::WorkspaceRecipe;
use serde::{Deserialize, Serialize};

/// Which pane the chrome spoke for, in the file's vocabulary.
///
/// A twin of `crate::pane::PaneSide` rather than that enum itself, for the
/// same reason `DeclaredLayout` is a twin of `CanvasLayout`: the file is a
/// user-facing contract and must not drift when the canvas grows a side a file
/// should not name.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SavedFocus {
    /// quantick's own chart.
    Flow,
    /// The timeframe chart beside it.
    Time,
}

/// Where the drawing rail was docked, in the file's vocabulary.
///
/// `Right` survives here as a *reading* vocabulary only: the rail no longer
/// offers the right edge (see `crate::toolrail::ToolboxDock`), but a
/// `ui-state.toml` written before that still says `right`, and refusing to
/// parse it would throw away the whole file — every other remembered panel
/// with it. It loads as `Left` and is written back as `left`, so the
/// migration happens once and is visible in the file afterwards.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SavedRailDock {
    Left,
    Right,
    Top,
    Bottom,
}

/// Which dock tab was open, in the file's vocabulary. Absent means the dock
/// was collapsed to its strip, which is a state in its own right.
///
/// `L2` and `Bubbles` survive as a *reading* vocabulary only: those settings left
/// the dock for the order-flow panel, and a file that still names one opens that
/// panel on that section.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SavedDockTab {
    L2,
    Bubbles,
    Session,
    Trading,
    Trades,
    Strategies,
}

impl SavedDockTab {
    /// The order-flow panel section this old tab's settings moved to.
    #[must_use]
    pub const fn panel_section(self) -> Option<PanelSection> {
        match self {
            Self::L2 => Some(PanelSection::L2),
            Self::Bubbles => Some(PanelSection::Bubbles),
            Self::Session | Self::Trading | Self::Trades | Self::Strategies => None,
        }
    }
}

/// One remembered market and how its canvas was arranged.
///
/// Bar specs are stored as the `kind:parameter` text `default_bars` already
/// uses (`tick:50`, `time:1m`) rather than as a tagged struct: the file stays
/// hand-editable in the vocabulary the config documents, and
/// `quantick_engine::bar_registry::BarRegistry::parse` is the one gate both go through — so a hand-edited
/// workspace can never open a chart no control could have produced.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SavedTab {
    /// Feed id, as the config names it.
    pub feed: String,
    /// Symbol, as the feed offers it.
    pub symbol: String,
    /// Which charts the canvas showed.
    pub layout: DeclaredLayout,
    /// The context column's share of the canvas width.
    #[serde(default)]
    pub split_fraction: Option<f32>,
    /// Whether the context column was collapsed to its rail.
    ///
    /// Additive with a default, per this module's own migration policy: a
    /// workspace written before the rail existed is a workspace whose column
    /// was open, not an unreadable one. The width it springs back to is
    /// `split_fraction`, which such a file already carries.
    #[serde(default)]
    pub context_collapsed: bool,
    /// Whether the flow chart is folded to the right rail.
    #[serde(default)]
    pub flow_collapsed: bool,
    /// Context pane shares; zero means automatic sizing.
    #[serde(default)]
    pub context_heights: Vec<f32>,
    /// Folded context panes, in the same top-to-bottom order.
    #[serde(default)]
    pub context_panes_collapsed: Vec<bool>,
    /// The pane the chrome spoke for.
    #[serde(default)]
    pub focus: Option<SavedFocus>,
    /// Which context chart `focus = "time"` names, top to bottom from `0`.
    ///
    /// Absent — every file written while the split had one context chart —
    /// means the top one, which is the chart those files meant.
    #[serde(default)]
    pub focus_slot: usize,
    /// The flow pane's bar rule.
    pub flow_bars: String,
    /// The time pane's interval, when the tab had one.
    ///
    /// The *top* context chart's, kept under its old name so every workspace
    /// written so far still restores; `context_bars` carries the whole stack.
    #[serde(default)]
    pub time_bars: Option<String>,
    /// Every context chart's bar rule, top to bottom, when the tab had a
    /// stack. Empty in files written before the stack existed, which then
    /// fall back to `time_bars` for the top chart and the default below it.
    #[serde(default)]
    pub context_bars: Vec<String>,
    /// The layout the flow pane showed, by id in the layouts file. Absent in
    /// files written before a pane had a layout of its own: such a pane
    /// opens on the book's active layout, which is what every pane showed.
    #[serde(default)]
    pub flow_layout: Option<u64>,
    /// Each context chart's layout, top to bottom, by id in the layouts file.
    ///
    /// `LAYOUT_UNRECORDED` where the file does not say — a pane the session
    /// had not seeded yet when the workspace was written. A sentinel rather
    /// than a `None` because TOML has no null *inside an array*: `toml` skips
    /// a `None` struct field (which is why `Self::flow_layout` may be one),
    /// but answers a `None` element with `UnsupportedNone`, and `save`
    /// answers a failed serialize by writing nothing at all — so a single
    /// unseeded pane would have cost the trader every tab in the file.
    #[serde(default)]
    pub context_layouts: Vec<u64>,
    /// Whether the flow pane's on-chart indicator legend was folded to its
    /// count puck.
    ///
    /// Per pane, like the bar rules above and for the same reason: the corner
    /// pressure that makes a trader fold one chart's legend is not on the
    /// other. Absent means expanded — a workspace written before the fold
    /// existed opens exactly as it closed.
    #[serde(default)]
    pub flow_legend_collapsed: bool,
    /// Whether the time pane's legend was folded. See
    /// `Self::flow_legend_collapsed`; a tab that never showed the split
    /// simply never had one to fold.
    #[serde(default)]
    pub time_legend_collapsed: bool,
    /// The workspace this tab uses. Absent in a desk written before workspaces
    /// existed: the first run seeds one from what the tab shows.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub workspace: Option<String>,
    /// Distinguishes a current built-in reference from a legacy editable Default.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub protected_default: bool,
    /// Held edits left by New workspace; selecting that workspace restores them.
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub workspace_parked: std::collections::BTreeMap<String, WorkspaceRecipe>,
    /// The tab's unsaved copy of that recipe, present only while it differs, so
    /// an edited tab comes back still marked.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub workspace_copy: Option<WorkspaceRecipe>,
    /// What the tab's panes settled on, kept beside a held copy: the bar
    /// rules its workspace names none for are told from it after a relaunch.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub workspace_settled: Option<WorkspaceRecipe>,
    /// The tab's order-flow panel: open or not, and how wide.
    #[serde(default, skip_serializing_if = "OrderFlowPanel::is_default")]
    pub orderflow_panel: OrderFlowPanel,
    /// Local style records by pane address; an empty legacy file keeps its global seed.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub candle_styles: Vec<SavedPaneStyle>,
}

pub use crate::workspace_recipe::SavedPaneStyle;

impl SavedTab {
    /// A tab showing `symbol` on `feed`, every other field as a file that
    /// omits it reads: the one full literal, so a new field lands here and in
    /// the mappers, never in each caller.
    #[must_use]
    pub fn new(
        feed: impl Into<String>,
        symbol: impl Into<String>,
        layout: DeclaredLayout,
        flow_bars: impl Into<String>,
    ) -> Self {
        Self {
            feed: feed.into(),
            symbol: symbol.into(),
            layout,
            split_fraction: None,
            context_collapsed: false,
            flow_collapsed: false,
            context_heights: Vec::new(),
            context_panes_collapsed: Vec::new(),
            focus: None,
            focus_slot: 0,
            flow_bars: flow_bars.into(),
            time_bars: None,
            context_bars: Vec::new(),
            flow_layout: None,
            context_layouts: Vec::new(),
            flow_legend_collapsed: false,
            time_legend_collapsed: false,
            workspace: None,
            protected_default: false,
            workspace_parked: std::collections::BTreeMap::new(),
            workspace_copy: None,
            workspace_settled: None,
            orderflow_panel: OrderFlowPanel::default(),
            candle_styles: Vec::new(),
        }
    }

    /// Every layout id the tab's panes name.
    pub fn layout_ids(&self) -> impl Iterator<Item = crate::layout_document::LayoutId> + '_ {
        self.flow_layout
            .into_iter()
            .chain(self.context_layouts.iter().copied())
            .filter(|id| *id != LAYOUT_UNRECORDED)
            .map(crate::layout_document::LayoutId)
    }

    /// The panel this tab opens with: its own, or, on the tab that was active and
    /// is `showing` its flow pane when an old file left an L2 or Bubbles dock tab
    /// on screen, opened on that section. A hidden dock showed no tab.
    #[must_use]
    pub fn restored_panel(&self, chrome: Option<&SavedChrome>, showing: bool) -> OrderFlowPanel {
        let mut panel = self.orderflow_panel.clone();
        let old_tab = chrome
            .filter(|chrome| chrome.dock_visible && showing)
            .and_then(|chrome| chrome.dock_tab);
        if let Some(section) = old_tab.and_then(SavedDockTab::panel_section) {
            panel.open_on(Some(section));
        }
        panel
    }
}

/// The single-instance chrome around the tabs.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SavedChrome {
    /// Display timezone, in whole minutes east of UTC.
    pub timezone_minutes: i32,
    /// Whether the dock (strip included) was on screen.
    pub dock_visible: bool,
    /// The open dock tab; absent means collapsed to the strip.
    #[serde(default)]
    pub dock_tab: Option<SavedDockTab>,
    /// Whether the drawing rail was on screen.
    pub rail_visible: bool,
    /// Which edge the rail was docked to.
    pub rail_dock: SavedRailDock,
    /// Whether the status bar showed fps/frame time.
    pub perf_readings: bool,
    /// Whether venue candle history was fetched in slices, newest first.
    ///
    /// Defaults to on rather than to `false`, which is what a missing field
    /// would otherwise mean: a workspace written before this switch existed
    /// describes a cockpit whose owner never chose the slower path, and
    /// reading their silence as "off" would hand them the old wait back with
    /// no way to know why.
    #[serde(default = "yes")]
    pub progressive_history: bool,
    /// What the History button's main click loads on a tab that has not
    /// pressed, as `quantick_feed::history_reach::HistoryReach::token` writes
    /// it (`hours:N`, `sessions:N`; the old `page`, `previous-session` and
    /// `span` still read). Absent, or a token this release does not know,
    /// restores the default: yesterday.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub history_reach: Option<String>,
    /// What a saved legacy `span` reach meant, in minutes of traded time; it
    /// loads as the `hours:N` target covering it. Absent restores the
    /// configured default.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub history_reach_span_minutes: Option<u32>,
    /// Whether a chart cut by trades carried the venue's candles in front of
    /// its bars.
    ///
    /// Defaults to off, which is also what a file written before the switch
    /// existed means: that cockpit's owner never asked for a prefix on a tick
    /// chart, and reading their silence as "on" would put candles in front of
    /// bars they never chose to see.
    #[serde(default)]
    pub venue_lead_in: bool,
    /// Whether a MetaTrader tab records the venue's deal counter on its own.
    /// Absent follows the feed config's `record_deals`; a file written before
    /// the recorder existed therefore changes nothing.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub record_deals: Option<bool>,
    /// Where the trader parked the drawing-properties popup, in screen points,
    /// or absent while it still places itself beside the object it configures.
    ///
    /// One position for every tool on the rail, because there is one window:
    /// the popup is rebuilt for whatever is selected, so a trader who drags it
    /// out of the way once has moved it for the next drawing too — which is
    /// the whole reason to move it. A position per tool would put the window
    /// somewhere new on every selection, which is the behaviour being fixed.
    ///
    /// Absent in files written before this field, and absent again after the
    /// double-click that restores automatic placement; either way the app
    /// places the popup itself, exactly as it did before this field existed.
    ///
    /// Screen points, and deliberately *not* repaired here: a position that no
    /// longer fits — a smaller window, the rail on another edge — is clamped
    /// into the chart when the popup draws, by the same code that repairs one
    /// dragged half off screen. The file records what the trader did; the
    /// screen decides what is still possible.
    #[serde(default)]
    pub inspector_position: Option<[f32; 2]>,
    /// Which order-flow panel sections are open, per asset.
    #[serde(default, skip_serializing_if = "AssetFolds::is_empty")]
    pub orderflow_folds: AssetFolds,
}

impl SavedChrome {
    /// The chrome a section naming only its required keys reads as, every
    /// other field at what a file that omits it restores: the one full
    /// literal besides the app's capture, so a new field lands here and in
    /// that mapper, never in each caller.
    #[must_use]
    pub fn new(
        timezone_minutes: i32,
        dock_visible: bool,
        rail_visible: bool,
        rail_dock: SavedRailDock,
        perf_readings: bool,
    ) -> Self {
        Self {
            timezone_minutes,
            dock_visible,
            dock_tab: None,
            rail_visible,
            rail_dock,
            perf_readings,
            progressive_history: yes(),
            history_reach: None,
            history_reach_span_minutes: None,
            venue_lead_in: false,
            record_deals: None,
            inspector_position: None,
            orderflow_folds: AssetFolds::default(),
        }
    }
}

pub const LAYOUT_UNRECORDED: u64 = 0;
const fn yes() -> bool {
    true
}

#[cfg(test)]
mod tests {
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
}
