//! The window's adapter onto `quantick_control_handlers::chart`: only what the
//! window can say — where its last frame laid a pane out, which tab and side
//! it sits on, and what its feed provides.

use quantick_chart::style::ChartStyle;
use quantick_control::{error::ControlError, wire::WireU64};
pub(crate) use quantick_control_handlers::chart::chart_window_prevalidated;
use quantick_control_handlers::chart::{
    ChartPaneEntry, ChartPaneSource, ChartPort, MissingPane, PaneFraming,
};
use quantick_control_handlers::chart_layer::{LayerBlocked, LayerRead};
use quantick_control_handlers::chart_settings::ChartStylePort;
pub(crate) use quantick_control_handlers::wire::chart::*;
use quantick_control_handlers::wire::chart_settings::{ChartSettingsInput, ChartSettingsResult};
use quantick_control_handlers::wire::layers::LayerSnapshot;
use quantick_layers::ChartLayer;
use quantick_stores::candle_presets::PresetError;

use quantick_engine::Bar;

use crate::{
    app::control_host::ControlPort,
    config::AppConfig,
    pane::{ChartPane, PaneSide},
    state::ChartState,
    tab::Tab,
};

use super::types::{DecimalRange, canonical_f32, canonical_f64, wire_usize};

impl ChartPort for dyn ControlPort {
    fn visit_chart_panes(&self, visit: &mut dyn FnMut(ChartPaneEntry<'_>, PaneFraming)) {
        let reads = self.tab_reads();
        let active = reads.active_tab_index();
        let config = reads.config();
        for (tab_index, tab) in reads.tabs().iter().enumerate() {
            let tab_id = reads.tabs().id_at(tab_index);
            let focused = tab.focused_side();
            let drawn = tab.drawn_panes();
            for (pane, side) in tab.panes() {
                let visible = drawn.shows(side);
                let framing = PaneFraming {
                    visible: tab_index == active && visible,
                    focused: tab_index == active && focused == side,
                };
                let read = PaneRead { tab, pane, config };
                let on_screen = tab_index == active;
                visit(entry(tab_id, tab, side, &read, on_screen), framing);
            }
        }
    }

    fn price_tag_progress(&self, tab_id: u64) -> bool {
        self.workspace().layout_state().bar_progress_on(tab_id)
    }

    fn visit_chart_pane(
        &self,
        tab_id: u64,
        pane_id: u64,
        visit: &mut dyn FnMut(ChartPaneEntry<'_>),
    ) -> Result<(), MissingPane> {
        let reads = self.tab_reads();
        let tab = reads.tabs().by_id(tab_id).ok_or(MissingPane::Tab)?;
        let on_screen = reads.tabs().id_at(reads.active_tab_index()) == tab_id;
        let (pane, side) = tab
            .panes()
            .find(|(pane, _)| pane.id == pane_id)
            .ok_or(MissingPane::Pane)?;
        let read = PaneRead {
            tab,
            pane,
            config: reads.config(),
        };
        visit(entry(tab_id, tab, side, &read, on_screen));
        Ok(())
    }
}

impl ChartStylePort for dyn ControlPort {
    fn drawing_autosave(
        &mut self,
        tab: u64,
        pane: u64,
        on: Option<bool>,
    ) -> Result<(bool, bool), ControlError> {
        super::addressed_pane::pane(self, WireU64::new(tab), WireU64::new(pane))?;
        self.workspace_calls()
            .layout()
            .drawing_autosave(tab, pane, on)
            .map_err(quantick_control_handlers::drawing_autosave::unavailable)
    }
    fn apply_chart_settings(
        &mut self,
        input: ChartSettingsInput,
    ) -> Result<ChartSettingsResult, PresetError> {
        self.workspace_calls().layers().chart_settings(input)
    }

    fn chart_style(&self) -> &ChartStyle {
        self.chrome_reads().style()
    }

    fn switch_chart_layer(&mut self, tab_id: u64, pane_id: u64, layer_id: &str, visible: bool) {
        let reads = self.tab_reads();
        let Some(index) = reads.tabs().position(tab_id) else {
            return;
        };
        let found = reads
            .tab_at(index)
            .and_then(|tab| tab.panes().find(|(pane, _)| pane.id == pane_id));
        let Some((pane, side)) = found else { return };
        let Some(layer) = pane.layers.registry().resolve(layer_id) else {
            return;
        };
        let mut calls = self.workspace_calls();
        calls.layers().set_visible(index, side, layer, visible);
    }

    fn set_price_tag_progress(
        &mut self,
        tab: u64,
        id: u64,
        on: bool,
    ) -> Result<bool, ControlError> {
        super::addressed_pane::pane(self, WireU64::new(tab), WireU64::new(id))?;
        let changed = self.workspace_calls().layers().set_bar_progress(tab, on);
        changed.ok_or_else(|| super::addressed_pane::invalid("the tab closed while the call ran"))
    }
}

fn entry<'a>(
    tab_id: u64,
    tab: &'a Tab,
    side: PaneSide,
    read: &'a PaneRead<'a>,
    on_screen: bool,
) -> ChartPaneEntry<'a> {
    ChartPaneEntry {
        tab_id,
        side: crate::control::pane_side_dto(side),
        pane_index: side.index(),
        feed_id: &tab.feed_id,
        symbol: &tab.symbol,
        pane: read,
        market_clock_ms: on_screen.then(|| tab.tape().market_now_ms()).flatten(),
    }
}

/// One pane with the tab and config its reads consult.
struct PaneRead<'a> {
    tab: &'a Tab,
    pane: &'a ChartPane,
    config: &'a AppConfig,
}

impl ChartPaneSource for PaneRead<'_> {
    fn pane_id(&self) -> u64 {
        self.pane.id
    }
    fn state(&self) -> &ChartState {
        &self.pane.series.state
    }
    fn pagination_revision(&self) -> u64 {
        self.pane.pagination_revision()
    }
    fn closed_slots(&self) -> usize {
        self.pane.closed_slots()
    }
    fn seam_slot(&self) -> usize {
        self.pane.seam_slot()
    }
    fn closed_bar(&self, slot: usize) -> Option<&Bar> {
        self.pane.closed_bar(slot)
    }
    fn venue_prefix(&self) -> &[Bar] {
        &self.pane.series.history_prefix
    }
    fn slot_open_time(&self, slot: usize) -> Option<i64> {
        self.pane.slot_open_time(slot)
    }
    fn visible_slots(&self) -> Option<(usize, usize)> {
        self.pane.visible_slots()
    }
    fn viewport(&self) -> ViewportSnapshot {
        viewport_snapshot(self.pane)
    }
    fn history_paging(&self) -> bool {
        self.tab.capabilities(self.config).history_paging
    }
    fn venue_record_starts_inside(&self, interval_ms: i64) -> bool {
        self.tab.session.venue_record_starts_inside(interval_ms)
    }
    fn provenance(&self) -> BarProvenanceContext {
        provenance_context(self.tab, self.config)
    }
    fn venue_candles(&self) -> Option<quantick_session::SeriesStatus> {
        (self.tab.session).candle_status(self.pane.series.state.spec().time_interval_ms())
    }
    fn layers(&self, style: &ChartStyle) -> Vec<LayerSnapshot> {
        let registered = self.pane.layers.registry().layers().iter();
        registered
            .map(|&layer| self.layer_snapshot(layer, style))
            .collect()
    }
    fn layer(&self, layer_id: &str, style: &ChartStyle) -> Option<LayerRead> {
        let layer = self.pane.layers.registry().resolve(layer_id)?;
        let blocked = self
            .pane
            .layer_blocked(layer, self.tab.capabilities(self.config));
        Some(LayerRead {
            layer: self.layer_snapshot(layer, style),
            blocked: blocked.map(|block| LayerBlocked {
                code: block.code,
                explanation: block.explanation,
            }),
        })
    }
}

impl PaneRead<'_> {
    /// One registered layer as the pane's menu reads it.
    fn layer_snapshot(&self, layer: ChartLayer, style: &ChartStyle) -> LayerSnapshot {
        let facts = self
            .pane
            .layer_facts(Some(self.tab.capabilities(self.config)));
        LayerSnapshot::from_policy(layer, self.pane.layer_switched_on(layer, style), facts)
    }
}

pub(crate) fn viewport_snapshot(pane: &ChartPane) -> ViewportSnapshot {
    let total = pane.slots();
    let (start, end) = pane.visible_slots().unwrap_or((0, 0));
    let price_range = pane.price_view.manual_range().or(pane.frame.auto_range);
    let chart_width_px = pane.frame.chart_area.map(|chart| {
        let right = pane.frame.candles_right.unwrap_or_else(|| chart.right());
        (right - chart.left()).max(0.0)
    });
    ViewportSnapshot {
        geometry_available: pane.frame.chart_area.is_some(),
        visible_start_slot: wire_usize(start),
        visible_end_slot_exclusive: wire_usize(end),
        pixels_per_bar: canonical_f32(pane.model.viewport.px_per_bar(), VIEWPORT_DECIMAL_PLACES)
            .expect("viewport pixels per bar is finite"),
        right_edge_bar: canonical_f32(
            pane.shown_viewport().right_edge_bar(total),
            VIEWPORT_DECIMAL_PLACES,
        )
        .expect("viewport right edge is finite"),
        follows_live: pane.shown_viewport().follows_live(),
        price_auto_fit: pane.price_view.is_auto(),
        price_axis_inverted: pane.price_view.is_inverted(),
        price_range: price_range.and_then(|(low, high)| {
            Some(DecimalRange {
                low: canonical_f64(low, PRICE_DECIMAL_PLACES)?,
                high: canonical_f64(high, PRICE_DECIMAL_PLACES)?,
            })
        }),
        chart_width_px: chart_width_px.and_then(|width| canonical_f32(width, PIXEL_DECIMAL_PLACES)),
        tape: pane
            .orderflow
            .as_ref()
            .and_then(|tape| tape.tape_view_snapshot()),
    }
}

fn provenance_context(tab: &Tab, config: &AppConfig) -> BarProvenanceContext {
    // One vocabulary with the feed scope: the same tab must never be
    // described two ways.
    let provenance = super::feed::market_data_provenance(tab, config);
    BarProvenanceContext {
        engine_price: provenance.price,
        engine_volume: provenance.volume,
        engine_side: provenance.aggressor_side,
        venue_aggressor_split: tab.capabilities(config).ohlcv_aggressor_split,
    }
}

/// One bar of `pane` on the wire, as the window read and the pointer read
/// both put it.
pub(crate) fn bar_snapshot(
    tab: &Tab,
    pane: &ChartPane,
    slot: usize,
    bar: &Bar,
    state: BarStateDto,
    config: &AppConfig,
) -> BarSnapshot {
    let provenance = provenance_context(tab, config);
    let read = PaneRead { tab, pane, config };
    quantick_control_handlers::chart::bar_snapshot(&read, slot, bar, state, &provenance)
}

/// Read one append-only page of closed chart bars, stamped now.
#[cfg(test)]
pub(crate) fn chart_window(
    app: &crate::app::ControlWindow,
    instance_id: &quantick_control::id::InstanceId,
    query: &ChartWindowQuery,
    cursor: Option<&quantick_control::cursor::PageCursor>,
) -> Result<ChartWindowPage, ControlError> {
    let canonical_query = serde_json::to_value(query)
        .map_err(|error| ControlError::invalid_request(format!("invalid chart query: {error}")))?;
    let now = crate::metrics::wall_clock_ms();
    chart_window_prevalidated(app, instance_id, query, &canonical_query, cursor, now)
}
