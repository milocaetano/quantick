//! Chart summary and append-only paginated bar-window projections.
//!
//! Each open tab lends its panes through [`ChartTab`], each pane through
//! [`ChartPaneSource`]: the composed series it already keeps headless
//! (`PaneSeriesRead`), and the framing only the window knows — the viewport
//! its last frame laid out, which side the pane sits on, whether its canvas
//! draws it, and what its feed can page. Everything a read decides from those
//! is here: which tab is on screen and so which panes read as visible and
//! focused, whose market clock is read, the summary's wire shape, which pane
//! a window read names and the refusal when it names none, the page
//! selection, and the provenance marks a bar knowingly short of its bucket
//! carries.
//!
//! Rate class: a capture or a read. The summary's revision key is the
//! summary itself, so it runs once per capture, never per frame.

use std::collections::BTreeMap;

use quantick_chart::pane_series::PaneSeriesRead;
use quantick_chart::style::ChartStyle;
use quantick_control::{
    annotation::PaneSideDto,
    cursor::PageCursor,
    error::ControlError,
    id::{InstanceId, ModuleId, SnapshotScopeId},
    registry::ModuleDescriptor,
    wire::{WireU64, canonical_decimal, wire_usize},
};
use quantick_control_host::projection::ProjectionRegistryError;
use quantick_control_wire::chart::{
    BarProgressSnapshot, BarProvenanceContext, BarSnapshot, BarStateDto, ChartCoverage,
    ChartPaneSnapshot, ChartSnapshot, ChartWindowPage, ChartWindowQuery, ChartWindowSelection,
    MODULE_ID, OMITTED_WINDOW_MODULE_IDS, SCHEMA_VERSION, SCOPE_ID, VenueCandleState,
    VenueCandleStatus, ViewportSnapshot,
};
use quantick_control_wire::layers::LayerSnapshot;
use quantick_engine::Bar;
use quantick_sources::candle_series::{SeriesState, SeriesStatus};

use crate::chart_layer::LayerRead;
use crate::tabs::OpenTabs;
use quantick_control_host::projection::ProjectionRegistry;
use quantick_stores::config::AppConfig;
use quantick_stores::footprint_config::FootprintConfig;
use quantick_stores::pane_setting::PaneSettingValue;

pub mod tab_pane;

/// One chart pane as the chart projections read it.
pub trait ChartPaneSource {
    /// The pane's stable id.
    fn pane_id(&self) -> u64;
    /// The pane's composed series: the venue prefix before the seam, then
    /// the bars the engine cut from prints and the forming one. Every slot
    /// a read names counts across both.
    fn series(&self) -> PaneSeriesRead<'_>;
    /// The revision a rewrite of the closed-bar prefix advances; live
    /// appends do not.
    fn pagination_revision(&self) -> u64;
    /// The slots the last frame showed; `None` before it laid the pane out.
    fn visible_slots(&self) -> Option<(usize, usize)>;
    /// The pane's framing as the last frame laid it out.
    fn viewport(&self) -> ViewportSnapshot;
    /// Whether the pane's feed can page older trades.
    fn history_paging(&self) -> bool;
    /// Whether the venue's record starts inside the first bucket of an
    /// `interval_ms` bar, so the oldest venue bar is cut short.
    fn venue_record_starts_inside(&self, interval_ms: i64) -> bool;
    /// The pane's market-data provenance, in the feed scope's vocabulary.
    fn provenance(&self) -> BarProvenanceContext;
    /// The venue candles the pane's prefix is built from; `None` for a pane
    /// that reads none.
    fn venue_candles(&self) -> Option<SeriesStatus> {
        None
    }
    /// What each registered pane setting is on, the footprint's read over the
    /// `window`'s setup; `None` for a pane that keeps no settings.
    fn settings(
        &self,
        _window: Option<&FootprintConfig>,
    ) -> Option<BTreeMap<String, PaneSettingValue>> {
        None
    }
    /// The pane's registered layers in its menu's order, as the menu reads
    /// each under the window's `style`.
    fn layers(&self, style: &ChartStyle) -> Vec<LayerSnapshot>;
    /// The registered layer `layer_id`, with why its switch is greyed out
    /// when it is; `None` when the pane registers no such layer.
    fn layer(&self, layer_id: &str, style: &ChartStyle) -> Option<LayerRead>;
}

/// One pane with where it sits: its tab, its side and its market.
pub struct ChartPaneEntry<'a> {
    pub tab_id: u64,
    pub side: PaneSideDto,
    pub pane_index: usize,
    pub feed_id: &'a str,
    pub symbol: &'a str,
    pub pane: &'a dyn ChartPaneSource,
    /// The tab's market clock: the replay's playhead while replaying, the
    /// last print advanced by the host's own time live; `None` before a print,
    /// and for a tab off screen, whose clock only advances while it is drawn:
    /// such a tab reads a time rule on its trades' own time instead.
    pub market_clock_ms: Option<i64>,
}

/// Whether the trader sees a pane and drives it: what the summary reports,
/// and the window read does not.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct PaneFraming {
    /// On the tab on screen, and laid out by its canvas.
    pub visible: bool,
    /// On the tab on screen, and the pane the keyboard drives.
    pub focused: bool,
}

/// Which part of a window read's address named nothing.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum MissingPane {
    Tab,
    Pane,
}

/// One pane as its tab lends it.
pub struct ChartTabPane<'a> {
    pub side: PaneSideDto,
    /// The pane's address: `0` the flow chart, `1..` the context stack.
    pub pane_index: usize,
    /// Whether the tab's canvas lays the pane out.
    pub drawn: bool,
    /// Whether it is the tab's focused pane.
    pub focused: bool,
    pub pane: &'a dyn ChartPaneSource,
}

/// One open tab as the chart reads see it, lent through [`OpenTabs`]: its
/// market, its clock and its panes, each read where it lives, never copied
/// or boxed for the visit. Whether the tab is on screen is decided here, from
/// the directory, never by the tab.
pub trait ChartTab {
    /// The tab's `(feed_id, symbol)`.
    fn chart_market(&self) -> (&str, &str);
    /// The tab's market clock: the replay's playhead while replaying, the
    /// last print advanced by the host's own time live; `None` before a
    /// print. Read only for the tab on screen, whose clock advances while it
    /// is drawn.
    fn market_clock_ms(&self) -> Option<i64>;
    /// Visit the tab's panes in its order, each read under `config`.
    fn visit_chart_panes(&self, config: &AppConfig, visit: &mut dyn FnMut(ChartTabPane<'_>));
}

/// What the workspace alone holds for the chart reads. A handler reaches it
/// through the read lend, `OpenTabs<Tab: ChartTab, Workspace: ChartPort>`.
pub trait ChartPort {
    /// Whether tab `tab_id`'s market prints the forming bar's progress on
    /// its last-price tag.
    fn price_tag_progress(&self, tab_id: u64) -> bool;
    /// The window's shared chart style, which holds the switches of the
    /// layers no pane owns alone, the grid among them.
    fn chart_style(&self) -> &quantick_chart::style::ChartStyle;
    /// The footprint setup a pane without its own draws with; `None` where the
    /// host keeps none.
    fn footprint_setup(&self) -> Option<&FootprintConfig> {
        None
    }
}

/// Visit every pane of every open tab, tab by tab in screen order, with its
/// framing.
pub fn visit_chart_panes<H: OpenTabs<Tab: ChartTab> + ?Sized>(
    app: &H,
    visit: &mut dyn FnMut(ChartPaneEntry<'_>, PaneFraming),
) {
    let active = app.active_tab_index();
    for index in 0..app.tab_count() {
        if let Some(tab) = app.open_tab(index) {
            let tab_id = app.tab_id_at(index);
            visit_tab(tab_id, tab, index == active, app.config(), visit);
        }
    }
}

/// Visit the pane `pane_id` on the tab `tab_id`, or say which part of the
/// address named nothing.
///
/// # Errors
/// [`MissingPane::Tab`] when no open tab has `tab_id`, [`MissingPane::Pane`]
/// when that tab has no pane `pane_id`.
pub fn visit_chart_pane<H: OpenTabs<Tab: ChartTab> + ?Sized>(
    app: &H,
    tab_id: u64,
    pane_id: u64,
    visit: &mut dyn FnMut(ChartPaneEntry<'_>),
) -> Result<(), MissingPane> {
    let index = app.tab_position(tab_id).ok_or(MissingPane::Tab)?;
    let tab = app.open_tab(index).ok_or(MissingPane::Tab)?;
    let on_screen = index == app.active_tab_index();
    let mut found = false;
    visit_tab(tab_id, tab, on_screen, app.config(), &mut |entry, _| {
        if !found && entry.pane.pane_id() == pane_id {
            found = true;
            visit(entry);
        }
    });
    found.then_some(()).ok_or(MissingPane::Pane)
}

fn visit_tab<T: ChartTab + ?Sized>(
    tab_id: u64,
    tab: &T,
    on_screen: bool,
    config: &AppConfig,
    visit: &mut dyn FnMut(ChartPaneEntry<'_>, PaneFraming),
) {
    let (feed_id, symbol) = tab.chart_market();
    let market_clock_ms = on_screen.then(|| tab.market_clock_ms()).flatten();
    tab.visit_chart_panes(config, &mut |seat| {
        let framing = PaneFraming {
            visible: on_screen && seat.drawn,
            focused: on_screen && seat.focused,
        };
        let entry = ChartPaneEntry {
            tab_id,
            side: seat.side,
            pane_index: seat.pane_index,
            feed_id,
            symbol,
            pane: seat.pane,
            market_clock_ms,
        };
        visit(entry, framing);
    });
}

/// Dock the chart module and its summary scope.
pub fn register<H>(registry: &mut ProjectionRegistry<H>) -> Result<(), ProjectionRegistryError>
where
    H: OpenTabs<Tab: ChartTab, Workspace: ChartPort> + ?Sized + 'static,
{
    let module_id = crate::ids::registry_id(ModuleId::new(MODULE_ID))?;
    registry.register_module(
        ModuleDescriptor {
            id: module_id.clone(),
            title: "Chart".to_owned(),
            description: "Pane framing, bar construction, and visible market coverage.".to_owned(),
        },
        snapshot::<H>,
    )?;
    registry.register_scope(
        crate::ids::registry_id(SnapshotScopeId::new(SCOPE_ID))?,
        module_id,
        SCHEMA_VERSION,
        "Chart summary",
        "Reports every pane's bar rule, revisions, viewport, price range, and coverage.",
        &["observe", "observe.market", "observe.chart"],
        |app, _| snapshot(app),
    )
}

/// Every pane's summary, tab by tab.
pub fn snapshot<H: OpenTabs<Tab: ChartTab, Workspace: ChartPort> + ?Sized>(
    app: &H,
) -> ChartSnapshot {
    let mut panes = Vec::new();
    let workspace = app.workspace_reads();
    visit_chart_panes(app, &mut |entry, framing| {
        panes.push(pane_snapshot(&entry, framing, workspace));
    });
    ChartSnapshot { panes }
}

fn pane_snapshot<W: ChartPort + ?Sized>(
    entry: &ChartPaneEntry<'_>,
    framing: PaneFraming,
    workspace: &W,
) -> ChartPaneSnapshot {
    let pane = entry.pane;
    let series = pane.series();
    let state = series.state;
    let seam = series.seam_slot();
    let rule = state.rule_diagnostics();
    ChartPaneSnapshot {
        tab_id: WireU64::new(entry.tab_id),
        pane_id: WireU64::new(pane.pane_id()),
        side: entry.side,
        pane_index: wire_usize(entry.pane_index),
        feed_id: entry.feed_id.to_owned(),
        symbol: entry.symbol.to_owned(),
        visible: framing.visible,
        focused: framing.focused,
        bar_spec: state.spec().into(),
        timeline_revision: WireU64::new(state.timeline_revision()),
        pagination_revision: WireU64::new(pane.pagination_revision()),
        closed_bar_count: wire_usize(series.closed_slots()),
        uncounted_prints: Some(WireU64::new(rule.uncounted_trades)),
        inferred_price_step: state.inferred_price_step().map(canonical_decimal),
        held_prints: Some(WireU64::new(rule.held_prints)),
        off_grid_prints: Some(WireU64::new(rule.off_grid_prints)),
        late_prints: Some(WireU64::new(rule.late_prints)),
        venue_history_bar_count: wire_usize(seam),
        backfill_boundary_slot: state
            .backfill_boundary()
            .map(|boundary| wire_usize(seam + boundary)),
        has_in_progress_bar: state.partial().is_some(),
        bar_progress: state.bar_progress_at(entry.market_clock_ms).map(|reading| {
            BarProgressSnapshot {
                done: canonical_decimal(reading.done()),
                target: reading.target().map(canonical_decimal),
                unit: reading.unit().to_owned(),
            }
        }),
        price_tag_progress: Some(workspace.price_tag_progress(entry.tab_id)),
        settings: pane.settings(workspace.footprint_setup()),
        viewport: pane.viewport(),
        coverage: coverage(pane),
    }
}

fn coverage(pane: &dyn ChartPaneSource) -> ChartCoverage {
    let series = pane.series();
    let oldest = series.slot_open_time(0);
    let newest = (series.state.partial())
        .or_else(|| series.state.bars().last())
        .or_else(|| series.history_prefix.last())
        .map(|bar| bar.close_time);
    ChartCoverage {
        oldest_open_time_unix_ms: oldest,
        newest_close_time_unix_ms: newest,
        older_history_paging_supported: pane.history_paging(),
        venue_prefix_present: !series.history_prefix.is_empty(),
        venue_candles: pane.venue_candles().map(|status| VenueCandleStatus {
            state: match status.state {
                SeriesState::Idle => VenueCandleState::Idle,
                SeriesState::Loading => VenueCandleState::Loading,
                SeriesState::Exhausted => VenueCandleState::Exhausted,
            },
            interval_ms: status.interval_ms,
            candles_held: wire_usize(status.candles_held),
            oldest_open_time_unix_ms: status.oldest_open_ms,
            last_reply_short: status.last_reply_short,
            late_candles: Some(WireU64::new(status.late_candles)),
        }),
    }
}

/// One bar on the wire, with the marks of a bar knowingly short of its
/// bucket: the seam bar missing the stretch before its first print, the
/// oldest venue bar the record's start cuts into.
pub fn bar_snapshot<P: ChartPaneSource + ?Sized>(
    pane: &P,
    slot: usize,
    bar: &Bar,
    state: BarStateDto,
    context: &BarProvenanceContext,
) -> BarSnapshot {
    let series = pane.series();
    let model = series.state;
    let mut snapshot = BarSnapshot::from_bar(
        slot,
        bar,
        state,
        series.seam_slot(),
        model.backfill_boundary(),
        context,
    );
    if slot == series.seam_slot() {
        if let Some(lead) = model.venue_lead() {
            snapshot.mark_venue_lead(lead, context);
        }
        if model.seam_bar_partial() {
            snapshot.mark_partial();
        }
    } else if slot == 0
        && (model.spec().time_interval_ms())
            .is_some_and(|interval| pane.venue_record_starts_inside(interval))
    {
        snapshot.mark_partial();
    }
    snapshot
}

/// Gateway path for a query parsed, schema-checked, and canonicalized away
/// from the application thread: one append-only page of closed chart bars.
/// A live append is allowed; a prefix install, backfill, reset, or bar-spec
/// rebuild advances the pane's pagination revision and returns
/// `control.page_stale`. `captured_at_unix_ms` is the caller's clock.
pub fn chart_window_prevalidated<H: OpenTabs<Tab: ChartTab, Workspace: ChartPort> + ?Sized>(
    app: &H,
    instance_id: &InstanceId,
    query: &ChartWindowQuery,
    canonical_query: &serde_json::Value,
    cursor: Option<&PageCursor>,
    captured_at_unix_ms: i64,
) -> Result<ChartWindowPage, ControlError> {
    query.validate_page_size()?;
    let mut page = None;
    let (tab_id, pane_id) = (query.tab_id.get(), query.pane_id.get());
    visit_chart_pane(app, tab_id, pane_id, &mut |entry| {
        page = Some(window_page(
            &entry,
            instance_id,
            query,
            canonical_query,
            cursor,
            captured_at_unix_ms,
        ));
    })
    .map_err(|missing| match missing {
        MissingPane::Tab => ControlError::invalid_request("chart window names an unknown tab"),
        MissingPane::Pane => unknown_pane(),
    })?;
    page.unwrap_or_else(|| Err(unknown_pane()))
}

fn unknown_pane() -> ControlError {
    ControlError::invalid_request("chart window names an unknown pane on the requested tab")
}

fn window_page(
    entry: &ChartPaneEntry<'_>,
    instance_id: &InstanceId,
    query: &ChartWindowQuery,
    canonical_query: &serde_json::Value,
    cursor: Option<&PageCursor>,
    captured_at_unix_ms: i64,
) -> Result<ChartWindowPage, ControlError> {
    let pane = entry.pane;
    let series = pane.series();
    let closed = series.closed_slots();
    let consistency_revision = WireU64::new(pane.pagination_revision());
    let selection = ChartWindowSelection::resolve(
        query,
        instance_id,
        canonical_query,
        cursor,
        consistency_revision,
        closed,
        pane.visible_slots(),
    )?;
    let provenance = pane.provenance();
    let items = selection
        .slots
        .clone()
        .filter_map(|slot| {
            series
                .closed_bar(slot)
                .map(|bar| bar_snapshot(pane, slot, bar, BarStateDto::Closed, &provenance))
        })
        .collect::<Vec<_>>();
    let bars = selection.complete(items)?;
    let in_progress_bar = (series.state.partial())
        .map(|bar| bar_snapshot(pane, closed, bar, BarStateDto::InProgress, &provenance));

    Ok(ChartWindowPage {
        captured_at_unix_ms,
        tab_id: query.tab_id,
        pane_id: query.pane_id,
        side: entry.side,
        feed_id: entry.feed_id.to_owned(),
        symbol: entry.symbol.to_owned(),
        consistency_revision,
        high_water_slot_exclusive: selection.high_water,
        viewport: pane.viewport(),
        bars,
        in_progress_bar,
        omitted_modules: OMITTED_WINDOW_MODULE_IDS
            .into_iter()
            .map(|id| quantick_control::id::static_id(ModuleId::new(id)))
            .collect(),
    })
}

#[cfg(test)]
#[path = "chart_tests.rs"]
mod chart_tests;
