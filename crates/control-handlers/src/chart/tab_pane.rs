//! The session tab's panes as the chart reads see them, over any shell: each
//! pane's series, layers and framing, and the provenance its bars carry.
//!
//! Contract: the pane's own state is read off its [`PaneCore`]; what only the
//! window's last frame knows (the slots it showed, where it drew the chart,
//! the range its auto fit chose) comes through [`TabPane`]. Owner:
//! `quantick_control_handlers`.

use std::collections::BTreeMap;
use std::ops::Deref;

use quantick_chart::pane_series::PaneSeriesRead;
use quantick_chart::style::ChartStyle;
use quantick_control::wire::CanonicalDecimal;
use quantick_control::wire::{canonical_f32, canonical_f64, wire_usize};
use quantick_control_host::wire::DecimalRange;
use quantick_control_wire::chart::{
    BarProvenanceContext, BarSnapshot, BarStateDto, PIXEL_DECIMAL_PLACES, PRICE_DECIMAL_PLACES,
    VIEWPORT_DECIMAL_PLACES, ViewportSnapshot,
};
use quantick_control_wire::layers::LayerSnapshot;
use quantick_engine::Bar;
use quantick_layers::ChartLayer;
use quantick_session::SeriesStatus;
use quantick_session::pane_flow::OrderflowPane;
use quantick_session::pane_layers::FlowLayers;
use quantick_session::pane_stack::TabPane;
use quantick_session::tab::Tab;
use quantick_session::tab_shell::TabShell;
use quantick_stores::config::AppConfig;
use quantick_stores::footprint_config::FootprintConfig;
use quantick_stores::pane_setting::{self, PANE_SETTINGS, PaneSettingValue};

use super::ChartPaneSource;
use crate::axis_pane::NativeTape;
use crate::chart_layer::LayerRead;
use crate::feed_source::{MarketDataProvenance, SideOrigin, market_data_provenance};

/// One pane with the tab and config its reads consult.
pub(crate) struct PaneRead<'a, S: TabShell> {
    pub(crate) tab: &'a Tab<S>,
    pub(crate) pane: &'a S::Pane,
    pub(crate) config: &'a AppConfig,
}

impl<S: TabShell> ChartPaneSource for PaneRead<'_, S>
where
    S::Flow: FlowLayers,
{
    fn pane_id(&self) -> u64 {
        self.pane.id
    }
    fn series(&self) -> PaneSeriesRead<'_> {
        self.pane.series_read()
    }
    fn pagination_revision(&self) -> u64 {
        self.pane.pagination_revision()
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
        (self.tab.core.session).venue_record_starts_inside(interval_ms)
    }
    fn provenance(&self) -> BarProvenanceContext {
        provenance_context(self.tab, self.config)
    }
    fn venue_candles(&self) -> Option<SeriesStatus> {
        (self.tab.core.session).candle_status(self.pane.series.state.spec().time_interval_ms())
    }
    fn settings(
        &self,
        window: Option<&FootprintConfig>,
    ) -> Option<BTreeMap<String, PaneSettingValue>> {
        let footprint = &self.pane.presentation.footprint.config;
        let read = pane_setting::PaneRead {
            view: &self.pane.price_view,
            footprint: window.map(|window| footprint.resolve(window)),
        };
        Some(pane_setting::values(read, PANE_SETTINGS))
    }
    fn layers(&self, style: &ChartStyle) -> Vec<LayerSnapshot> {
        let registered = self.pane.layers.registry().layers().iter();
        registered
            .map(|&layer| self.layer_snapshot(layer, style))
            .collect()
    }
    fn layer(&self, layer_id: &str, style: &ChartStyle) -> Option<LayerRead> {
        let layer = self.pane.layers.registry().resolve(layer_id)?;
        Some(LayerRead {
            layer: self.layer_snapshot(layer, style),
            blocked: (self.pane).layer_blocked(layer, self.tab.capabilities(self.config)),
        })
    }
}

impl<S: TabShell> PaneRead<'_, S>
where
    S::Flow: FlowLayers,
{
    /// One registered layer as the pane's menu reads it.
    fn layer_snapshot(&self, layer: ChartLayer, style: &ChartStyle) -> LayerSnapshot {
        let read = self.pane.layer_read();
        let facts = read.facts(Some(self.tab.capabilities(self.config)));
        LayerSnapshot::from_policy(layer, read.switched_on(layer, style), facts)
    }
}

/// `pane`'s framing as its last frame laid it out: the slots and price range
/// it showed, the candles' scale and edge, and the native tape's frame.
pub fn viewport_snapshot<P: TabPane>(pane: &P) -> ViewportSnapshot
where
    P::Flow: FlowLayers + Deref<Target = OrderflowPane<P::Threads>>,
{
    let core = pane.core();
    let total = core.slots();
    let (start, end) = pane.visible_slots().unwrap_or((0, 0));
    // A manual range stands before the first fit exists.
    let price_range = (core.price_view.manual_range())
        .or_else(|| pane.auto_range().map(|auto| core.price_view.resolve(auto)));
    let drawn = pane.drawn_chart();
    let chart_width_px = drawn.map(|chart| {
        let right = chart.candles_right.unwrap_or(chart.area.right);
        (right - chart.area.left).max(0.0)
    });
    let shown = core.shown_viewport();
    ViewportSnapshot {
        geometry_available: drawn.is_some(),
        visible_start_slot: wire_usize(start),
        visible_end_slot_exclusive: wire_usize(end),
        pixels_per_bar: finite_f32(core.model.viewport.px_per_bar()),
        right_edge_bar: finite_f32(shown.right_edge_bar(total)),
        follows_live: shown.follows_live(),
        price_auto_fit: core.price_view.is_auto(),
        price_axis_inverted: core.price_view.is_inverted(),
        price_axis_flip_on_drag: Some(core.price_view.flips_on_drag()),
        price_axis_open: Some(core.price_view.is_axis_open()),
        trades: Some(crate::pane_menu::trade_display_snapshot(
            core.price_view.trades(),
        )),
        price_follows_live: Some(core.shows_live() && core.price_view.follows_last_price()),
        price_range: price_range.and_then(|(low, high)| {
            Some(DecimalRange {
                low: canonical_f64(low, PRICE_DECIMAL_PLACES)?,
                high: canonical_f64(high, PRICE_DECIMAL_PLACES)?,
            })
        }),
        chart_width_px: chart_width_px.and_then(|width| canonical_f32(width, PIXEL_DECIMAL_PLACES)),
        tape: (core.orderflow.as_deref()).and_then(NativeTape::tape_frame),
    }
}

/// A viewport scale, finite by construction, on the wire as a decimal.
#[allow(
    clippy::expect_used,
    reason = "the viewport keeps its scale and edge finite"
)]
fn finite_f32(value: f32) -> CanonicalDecimal {
    canonical_f32(value, VIEWPORT_DECIMAL_PLACES).expect("a finite value has a decimal form")
}

/// Where `tab`'s prices, volumes and aggressor sides come from, in the one
/// vocabulary every scope uses. The feed scope reports it per tab and the
/// chart scope stamps it on every bar; both call this, so the two can never
/// disagree about the same tab.
pub fn tab_provenance<S: TabShell>(tab: &Tab<S>, config: &AppConfig) -> MarketDataProvenance {
    let side = SideOrigin::of(config, &tab.core.active.0, tab.link.recording_header());
    market_data_provenance(tab.capabilities(config).traded_volume, &side)
}

fn provenance_context<S: TabShell>(tab: &Tab<S>, config: &AppConfig) -> BarProvenanceContext {
    let provenance = tab_provenance(tab, config);
    BarProvenanceContext {
        engine_price: provenance.price,
        engine_volume: provenance.volume,
        engine_side: provenance.aggressor_side,
        venue_aggressor_split: tab.capabilities(config).ohlcv_aggressor_split,
    }
}

/// One bar of `pane` on the wire, as the window read and the pointer read
/// both put it.
pub fn bar_snapshot<S: TabShell>(
    tab: &Tab<S>,
    pane: &S::Pane,
    slot: usize,
    bar: &Bar,
    state: BarStateDto,
    config: &AppConfig,
) -> BarSnapshot
where
    S::Flow: FlowLayers,
{
    let provenance = provenance_context(tab, config);
    let read = PaneRead { tab, pane, config };
    super::bar_snapshot(&read, slot, bar, state, &provenance)
}

#[cfg(test)]
#[path = "tab_pane_tests.rs"]
mod tests;
