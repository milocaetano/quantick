//! The window's layers over its tabs: a switch settles on its one owner, the
//! file keeps the trader's answers across a restart, and the map's switch
//! never reaches the recorder.

use std::path::PathBuf;

use quantick_chart::style::ChartStyle;
use quantick_chart_interaction::pane::PaneSide;
use quantick_layers::{ChartLayer, LayerActions, LayerRegistry};
use quantick_orderflow::LaneView;
use quantick_sources::link_request::{BookCommand, LinkRequest};
use quantick_stores::bubble_look::BubbleLook;
use quantick_stores::footprint_config::FootprintConfig;
use quantick_stores::paths::ResolvedStorePaths;
use quantick_stores::workspace_files::WorkspaceFiles;
use quantick_stores::workspaces::WorkspaceBookStore;
use quantick_workspace::arrangement::{Arrangement, TabId};
use quantick_workspace::canvas_layout::{CanvasLayout, PaneIdAllocator};
use quantick_workspace::layout_document::LayoutBook;
use quantick_workspace::layout_store::LayoutStore;
use quantick_workspace::lifetime::WorkspaceId;
use quantick_workspace::workspace_book::DEFAULT_WORKSPACE;
use rust_decimal::Decimal;

use super::TabLayers;
use crate::scratch::ScratchDir;
use crate::tab::test_support::{TestShell, TestTab, tab, tab_with_history, test_config};

/// One window over one test tab: the ports [`TabLayers`] lands on, over a
/// scratch directory of its own.
struct Window {
    tabs: Arrangement<TestTab>,
    files: WorkspaceFiles,
    style: ChartStyle,
    style_revision: u64,
    footprint: FootprintConfig,
    _dir: ScratchDir,
}

impl Window {
    /// A window on `tab`, booted as the app boots: the layers restored from a
    /// file the trader never wrote, which is the shipped default.
    fn on(tab: TestTab) -> Self {
        let dir = ScratchDir::new("tab-layers");
        let paths = ResolvedStorePaths {
            symbols: dir.join("symbols.toml"),
            chart_layers: dir.join("chart-layers.toml"),
            footprint_settings: dir.join("footprint.toml"),
            indicator_presets: dir.join("indicator_presets.toml"),
            ui_state: dir.join("ui_state.toml"),
            bubble_assets: dir.join("bubble_assets.toml"),
        };
        let layouts = LayoutStore::new(
            LayoutBook::starter(Vec::new()),
            dir.join("layouts.toml"),
            false,
        );
        let book = WorkspaceBookStore::open_at(dir.join("workspaces.toml"));
        let mut window = Self {
            tabs: Arrangement::new(WorkspaceId(0), TabId(1), tab),
            files: WorkspaceFiles::new(paths, layouts, book, dir.join("trades")),
            style: ChartStyle::default(),
            style_revision: 0,
            footprint: FootprintConfig::default(),
            _dir: dir,
        };
        // The tab wears its asset's bubbles and the feed starts the
        // recorder as it opens, as the app's does.
        let store = window.files.bubble_assets().clone();
        window.tab_mut().bind_asset_bubbles(&test_config(), &store);
        window.tab_mut().ensure_book_capture(&test_config());
        window.restore();
        window
    }

    /// A window on a fresh test tab.
    fn new() -> Self {
        Self::on(tab())
    }

    /// The same, with its chart-layers file at `path`.
    fn on_layers_file(path: PathBuf) -> Self {
        let mut window = Self::new();
        window.files.set_chart_layers_path(path);
        window
    }

    fn layers(&mut self) -> TabLayers<'_, TestShell> {
        TabLayers {
            tabs: &mut self.tabs,
            files: &mut self.files,
            style: &mut self.style,
            style_revision: &mut self.style_revision,
            footprint_config: &mut self.footprint,
        }
    }

    fn restore(&mut self) {
        self.layers().restore(&LayerRegistry::default());
    }

    /// File what moved, the pointer up.
    fn maintain(&mut self) {
        self.layers().maintain(false);
    }

    fn tab(&self) -> &TestTab {
        &self.tabs[0]
    }

    fn tab_mut(&mut self) -> &mut TestTab {
        self.tabs.runtime_mut(0)
    }

    /// Switch `layer` from the flow pane's menu, then settle what it left.
    fn switch_layer(&mut self, layer: ChartLayer, visible: bool) {
        let actions = &mut self.files.layers_mut().actions;
        (self.tabs.runtime_mut(0).flow_pane).set_layer_visible(layer, visible, actions);
        let _ = self.layers().apply_actions(0);
    }

    /// Whether the flow pane is painting `layer`.
    fn layer_on(&self, layer: ChartLayer) -> bool {
        self.tab().flow_pane.layer_visible(layer, &self.style)
    }

    fn mask(&self) -> u32 {
        self.tab().flow_pane.layer_read().mask(&self.style)
    }
}

#[test]
fn stale_grid_menu_target_does_not_redirect_to_the_focused_chart() {
    let mut window = Window::new();
    let before = window.style_revision;
    let actions = &mut window.files.layers_mut().actions;
    actions.grid = Some(false);
    actions.grid_pane = Some(u64::MAX);
    let _ = window.layers().apply_actions(0);
    let grid_on = |window: &Window| {
        (window.tab().flow_pane.layer_read()).switched_on(ChartLayer::Grid, &window.style)
    };
    assert!(grid_on(&window));
    assert_eq!(window.style_revision, before);
    window.files.layers_mut().actions.grid = Some(false);
    let _ = window.layers().apply_actions(0);
    assert!(!grid_on(&window));
    assert!(window.style_revision > before);
}

/// Restoring saved layers writes the tape's switch alone: the saved share and the
/// market's hold stay, and an old file's closed tape, waiting for this very restore,
/// survives it.
#[test]
fn restoring_the_layers_keeps_the_share_the_hold_and_an_old_closed_tape() {
    let dir = ScratchDir::new("restore-tape-switch");
    let path = dir.join("chart-layers.toml");
    std::fs::write(&path, "version = 1\n[layers]\ntape_chart = true\n").unwrap();
    let mut window = Window::on_layers_file(path);
    window.tab_mut().tape_mut().edit_config(|config| {
        config.live_lane.enabled = false;
        config.live_lane.width_share = 0.42;
        config.live_lane.market_hold.held = true;
    });
    window.restore();
    let lane = &window.tab().tape().cached_config().live_lane;
    assert!(lane.enabled, "the saved switch");
    assert_eq!(lane.width_share, 0.42, "the saved share, not the default");
    assert!(
        lane.market_held() && !lane.market_hold.stood_down,
        "the hold"
    );

    // An old preset's closed tape closes after the restore, on the next sync.
    let dress = "active = \"old\"\n[[presets]]\nname = \"old\"\n\
                 [presets.live_lane]\nwidth_share = 0.42\nfold = \"tape\"\n";
    let presets = quantick_stores::bubble_presets::parse(dress).unwrap();
    let loaded = (
        presets,
        quantick_stores::bubble_presets::PresetSource::Embedded,
        None,
    );
    let dir = ScratchDir::new("restore-old-preset");
    let path = dir.join("chart-layers.toml");
    std::fs::write(&path, "version = 1\n[layers]\ntape_chart = true\n").unwrap();
    let mut window = Window::on_layers_file(path);
    let store = window.files.bubble_assets().clone();
    let tab = window.tab_mut();
    let tape = &mut **tab.tape_mut();
    tape.look = BubbleLook::open(loaded, &mut tape.config);
    tab.bind_asset_bubbles(&test_config(), &store);
    window.restore();
    assert_eq!(
        window.tab().tape().cached_config().live_lane.view(),
        LaneView::Beside,
        "the restore put the switch back"
    );
    window.maintain();
    assert_eq!(
        window.tab().tape().cached_config().live_lane.view(),
        LaneView::CandlesOnly,
        "and the old preset's closure survived it"
    );
}

/// The layer menu writes through to whoever owns the layer, and touches
/// nothing else. A menu holding its own copy of "is the heatmap on" would
/// disagree with the toolbar the moment either one was used.
#[test]
fn each_layer_switch_moves_exactly_one_owner() {
    let mut window = Window::new();
    // What the chart opens with, and where that is decided: with no file
    // of the trader's own, `config/chart-layers.toml` is what reaches the
    // panes. The flow layers are on there — they are what the chart is
    // for — and only the backfill divider is held back.
    for (layer, expected) in [
        (ChartLayer::Heatmap, true),
        (ChartLayer::Bubbles, true),
        (ChartLayer::Footprint, true),
        (ChartLayer::LiveStrip, true),
        (ChartLayer::LaneMarks, true),
        (ChartLayer::DepthGaps, true),
        (ChartLayer::Grid, true),
        (ChartLayer::LastPrice, true),
        // A full-height rule across the candles for a boundary read once:
        // opt-in, like the market layers above it.
        (ChartLayer::BackfillDivider, false),
        (ChartLayer::SeamDivider, true),
        // A near-invisible rule and the axis's end/start times at every
        // day turn: on, so a chart spanning days says when each one ran.
        (ChartLayer::DaySeparator, true),
        (ChartLayer::Crosshair, true),
        (ChartLayer::PaperTrading, true),
        (ChartLayer::Drawings, true),
    ] {
        assert_eq!(
            window.layer_on(layer),
            expected,
            "{} opens in the wrong state",
            layer.id()
        );
    }

    // Volume dots are always on, so they have no switch to flip.
    for layer in ChartLayer::ALL
        .into_iter()
        .filter(|layer| *layer != ChartLayer::BubbleOverlapMerge)
    {
        let before: Vec<bool> = ChartLayer::ALL
            .into_iter()
            .map(|other| window.layer_on(other))
            .collect();
        let flipped = !window.layer_on(layer);
        window.switch_layer(layer, flipped);
        for (other, was) in ChartLayer::ALL.into_iter().zip(before) {
            let expected = if other == layer { flipped } else { was };
            assert_eq!(
                window.layer_on(other),
                expected,
                "switching {} moved {} too",
                layer.id(),
                other.id()
            );
        }
        window.switch_layer(layer, !flipped);
    }
}

/// Close the app with layers hidden, open it again, and the canvas comes
/// back the way it was left — through the same restore the constructor runs.
#[test]
fn layer_visibility_survives_a_restart() {
    let dir = ScratchDir::new("app-layers");
    let path = dir.join("chart-layers.toml");

    let mut window = Window::on_layers_file(path.clone());
    let mask = window.mask();
    window.files.layers_mut().record(mask);
    window.switch_layer(ChartLayer::Crosshair, false);
    window.switch_layer(ChartLayer::PaperTrading, false);
    window.switch_layer(ChartLayer::Grid, false);
    // Switched through the pane's own door rather than the menu: the save must
    // follow the state, not the widget that moved it.
    window.tab_mut().flow_pane.set_layer_visible(
        ChartLayer::Heatmap,
        true,
        &mut Default::default(),
    );
    // A market layer switched *on* has to come back on, which is why the
    // file records each layer's state instead of a list of hidden ones.
    window.switch_layer(ChartLayer::Bubbles, true);
    // The tape's three: this file is their only home (the order-flow preset
    // refuses to carry a switch), so without them the tape would open on
    // its defaults every single launch.
    window.switch_layer(ChartLayer::TapeHeatmap, false);
    window.switch_layer(ChartLayer::TapeChart, false);
    window.maintain();
    assert_eq!(
        window.files.layers().mask(),
        window.mask(),
        "a settled canvas writes nothing further"
    );

    let mut restored = Window::on_layers_file(path.clone());
    restored.restore();
    for (layer, expected) in [
        (ChartLayer::Crosshair, false),
        (ChartLayer::PaperTrading, false),
        (ChartLayer::Grid, true),
        (ChartLayer::Heatmap, true),
        (ChartLayer::Bubbles, true),
        (ChartLayer::LastPrice, true),
        (ChartLayer::Drawings, true),
        // Off, and its layer switch off under it — a tape put back on the
        // canvas has to be the tape that was taken off it, across a
        // restart as much as across a click.
        (ChartLayer::TapeChart, false),
        (ChartLayer::TapeHeatmap, false),
        (ChartLayer::TapeBubbles, true),
    ] {
        assert_eq!(
            restored.layer_on(layer),
            expected,
            "{} did not survive the restart",
            layer.id()
        );
    }
    // The lane marks belong to the order-flow preset; this file must not
    // have taken a second opinion on them.
    let text = std::fs::read_to_string(&path).expect("state file");
    assert!(!text.contains("lane_marks"), "{text}");
}

/// What every chart opens with takes the switches flipped on the `Default`
/// workspace alone: a saved workspace laying its Trail and heat map on the
/// active tab used to show both on every `Default` tab at the next launch,
/// where they were hidden. A switch no recipe speaks for is filed anywhere.
#[test]
fn a_saved_workspaces_layers_never_become_every_charts() {
    for (row, workspace, back, hidden_after) in [
        ("a saved workspace", Some("Scalp"), false, true),
        ("a saved workspace, then Default", Some("Scalp"), true, true),
        ("Default", None, false, false),
    ] {
        let dir = ScratchDir::new("workspace-layers");
        let path = dir.join("chart-layers.toml");
        let hidden = "version = 1\n[layers]\nheatmap = false\ntape_chart = false\n";
        std::fs::write(&path, hidden).unwrap();
        let mut window = Window::on_layers_file(path.clone());
        window.restore();
        let id = window.tabs.id_at(0);
        let book = window.files.book_mut().book_mut();
        book.open_tab(id);
        if let Some(name) = workspace {
            book.save_as(id, name).unwrap();
        }

        window.switch_layer(ChartLayer::Heatmap, true);
        window.switch_layer(ChartLayer::TapeChart, true);
        window.maintain();
        if back {
            let book = window.files.book_mut().book_mut();
            book.set(id, DEFAULT_WORKSPACE).unwrap();
        }
        window.switch_layer(ChartLayer::Drawings, false);
        window.maintain();

        assert!(window.layer_on(ChartLayer::TapeChart), "{row}: on screen");
        let mut next = Window::on_layers_file(path);
        next.restore();
        for layer in [ChartLayer::Heatmap, ChartLayer::TapeChart] {
            assert_eq!(!next.layer_on(layer), hidden_after, "{row}: {}", layer.id());
        }
        assert!(!next.layer_on(ChartLayer::Drawings), "{row}: drawings");
    }
}

/// The user's complaint made executable: hiding the map is pixels only.
/// The recorder keeps running, so reopening it finds the history whole
/// instead of a hole where the map was closed.
#[test]
fn hiding_the_heatmap_never_stops_the_recorder() {
    let mut tab = tab();
    tab.ensure_book_capture(&test_config());
    assert!(
        matches!(
            tab.port.requests.drain(..).next(),
            Some(LinkRequest::Book(BookCommand::SetCapture {
                enabled: true,
                ..
            }))
        ),
        "capture starts with the feed, not with the toggle"
    );
    let gaps_before = tab.tape_mut().health().gaps;

    tab.flow_pane
        .set_layer_visible(ChartLayer::Heatmap, true, &mut Default::default());
    assert!(tab.tape().depth_visible());

    tab.flow_pane
        .set_layer_visible(ChartLayer::Heatmap, false, &mut Default::default());
    assert!(!tab.tape().depth_visible(), "the map is hidden");
    assert!(tab.tape().enabled(), "the recorder is untouched");
    assert!(
        tab.port.requests.is_empty(),
        "showing or hiding the map sends no feed command"
    );

    tab.flow_pane
        .set_layer_visible(ChartLayer::Heatmap, true, &mut Default::default());
    tab.tape_mut().flush_for_test();
    assert!(tab.tape().depth_visible());
    assert_eq!(
        tab.tape_mut().health().gaps,
        gaps_before,
        "the toggle must not punch a coverage gap into the recording"
    );
}

/// The guard that keeps an always-on recorder honest: a source with no
/// depth pipeline — a replay, or a feed missing from the config — gets no
/// recorder and no command, however often the app asks.
#[test]
fn a_source_without_depth_starts_no_recorder() {
    let mut tab = tab();
    let generation = tab.next_book_generation();
    tab.tape_mut().set_enabled(false, generation);
    tab.core.feed_id = "not-in-the-config".to_owned();
    assert!(!tab.capabilities(&test_config()).book_capture);

    tab.ensure_book_capture(&test_config());
    assert!(!tab.tape().enabled());
    assert!(
        tab.port.requests.is_empty(),
        "a source with no book is never asked to record"
    );
}

/// A recorded book whose channel closes is reported through the tab's own
/// latch, and later drains keep it latched rather than reporting again.
#[test]
fn a_closed_depth_channel_is_reported_once_per_feed_handle() {
    let mut tab = tab();
    tab.ensure_book_capture(&test_config());
    tab.port.depth_closed = true;
    tab.drain_book_feed();
    assert!(tab.link.book.channel_closed_reported);
    tab.drain_book_feed();
    assert!(
        tab.link.book.channel_closed_reported,
        "subsequent frames keep the one-shot diagnostic latched"
    );
}

/// The instrument's price grid is a fact about the market, so both panes
/// of a split read it the same way — including while the footprint layer
/// is hidden on one of them.
///
/// This is the bug a trader saw as the same volume profile painting as a
/// wash on the time chart and as a slab on the flow chart. The two are one
/// object drawn by one function; what differed was the row height under
/// it, because the tab propagated the flow pane's capture bucket only
/// while the time pane's *footprint layer* was visible. A range profile
/// folds those same ladders with the layer hidden, so on WDO one chart
/// grouped at 0.01 and the other at 1 — a hundredfold difference in the
/// height of every row.
#[test]
fn both_panes_group_the_ladders_at_the_market_bucket_even_with_the_layer_hidden() {
    let mut tab = tab_with_history(200);
    tab.set_layout(CanvasLayout::TimeAndFlow);
    let style = ChartStyle::default();
    tab.apply_pending_layout(0, &test_config(), &style, &mut PaneIdAllocator::new());

    // Settle the book worker's tape-price grid before hiding the footprint
    // and testing propagation; the flow pane's draw adopts it for its own
    // ladders, as a frame with the footprint on does.
    tab.tape_mut().flush_for_test();
    let base = tab.tape_mut().capture_grouping_now();
    let replay = tab.flow_pane.series.set_footprint_group(base);
    tab.flow_pane.apply_series_effects(replay);
    tab.follow_market_footprint_group();
    assert_eq!(
        tab.pane(PaneSide::Flow).series.state.footprint_group(),
        Decimal::new(1, 1),
        "the fixture's ten-cent tape grid is published before the scenario"
    );

    // The bucket the flow pane's tape publishes for this market. That is
    // the one answer; the question is whether the other pane reaches it.
    let market_bucket = tab.pane(PaneSide::Flow).series.state.footprint_group();

    // The state the defect lived in: the layer off on both panes, and a
    // range profile on the time pane wanting the ladders anyway.
    for side in [PaneSide::Time(0), PaneSide::Flow] {
        tab.pane_mut(side).set_layer_visible(
            ChartLayer::Footprint,
            false,
            &mut LayerActions::default(),
        );
    }
    let frvp = quantick_drawings::DRAWING_TOOLS
        .into_iter()
        .find(|tool| tool.id() == quantick_drawings::frvp::TOOL_ID)
        .expect("frvp is registered");
    {
        let time = tab.pane_mut(PaneSide::Time(0));
        assert!(!time.drawings.place(
            frvp,
            quantick_drawings::ChartPoint::at_time(1.0, 100.0, None)
        ));
        assert!(time.drawings.place(
            frvp,
            quantick_drawings::ChartPoint::at_time(20.0, 105.0, None)
        ));
        // And put its ladders deliberately out of step, which is exactly
        // what a pane with no tape of its own drifts to when nothing hands
        // it the market's grid.
        time.series
            .state
            .set_footprint_group(market_bucket * Decimal::from(100));
    }
    assert_ne!(
        tab.pane(PaneSide::Time(0)).series.state.footprint_group(),
        market_bucket,
        "the panes really start out disagreeing, or this proves nothing"
    );

    tab.follow_market_footprint_group();
    tab.follow_market_footprint_group();

    let time_group = tab.pane(PaneSide::Time(0)).series.state.footprint_group();
    let flow_group = tab.pane(PaneSide::Flow).series.state.footprint_group();
    assert_eq!(
        time_group, flow_group,
        "one market, one price grid: the two panes must not disagree"
    );
    assert_eq!(
        time_group, market_bucket,
        "and it is the market's bucket, not either pane's default"
    );
}
