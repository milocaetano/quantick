//! The workspace's adapter onto `quantick_control_handlers::chart`: where the
//! window's last frame laid a pane out, which tab and side it sits on, and
//! what its feed provides under the config the window lends.

use quantick_chart::pane_series::PaneSeriesRead;
use quantick_chart::style::ChartStyle;
pub(crate) use quantick_control_handlers::chart::chart_window_prevalidated;
use quantick_control_handlers::chart::{ChartPaneSource, ChartPort, ChartTab, ChartTabPane};
use quantick_control_handlers::chart_layer::{LayerBlocked, LayerRead};
pub(crate) use quantick_control_handlers::wire::chart::*;
use quantick_control_handlers::wire::layers::LayerSnapshot;
use quantick_layers::ChartLayer;

use quantick_engine::Bar;

use crate::{app::control_host::WorkspaceRuntime, config::AppConfig, pane::ChartPane, tab::Tab};

use super::types::{DecimalRange, canonical_f32, canonical_f64, wire_usize};

impl ChartPort for WorkspaceRuntime {
    fn price_tag_progress(&self, tab_id: u64) -> bool {
        self.layout_state().bar_progress_on(tab_id)
    }

    fn chart_style(&self) -> &ChartStyle {
        &self.style
    }
}

impl ChartTab for Tab {
    fn chart_market(&self) -> (&str, &str) {
        (&self.core.feed_id, &self.core.symbol)
    }
    fn market_clock_ms(&self) -> Option<i64> {
        self.tape().market_now_ms()
    }
    fn visit_chart_panes(&self, config: &AppConfig, visit: &mut dyn FnMut(ChartTabPane<'_>)) {
        let (focused, drawn) = (self.focused_side(), self.drawn_panes());
        for (pane, side) in self.panes() {
            visit(ChartTabPane {
                side: crate::control::pane_side_dto(side),
                pane_index: side.index(),
                drawn: drawn.shows(side),
                focused: focused == side,
                pane: &PaneRead {
                    tab: self,
                    pane,
                    config,
                },
            });
        }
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
        self.tab
            .core
            .session
            .venue_record_starts_inside(interval_ms)
    }
    fn provenance(&self) -> BarProvenanceContext {
        provenance_context(self.tab, self.config)
    }
    fn venue_candles(&self) -> Option<quantick_session::SeriesStatus> {
        (self.tab.core.session).candle_status(self.pane.series.state.spec().time_interval_ms())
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
        price_axis_flip_on_drag: Some(pane.price_view.flips_on_drag()),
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

#[cfg(test)]
use quantick_control::error::ControlError;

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
