//! A chart pane's layer answers and switches, over the owner fields they read.
//!
//! Two views over the pane's layer fields, borrowed one by one:
//! [`PaneLayerRead`] answers, [`PaneLayerWrite`] switches. The pane lends
//! them out and keeps no layer policy of its own; the policy is
//! [`LayerState`]'s, every switch lands on the field that already owns it.
//! The order-flow owner is reached through [`FlowLayers`]: its reads are its
//! config's, its writes go through the doors its toolbar and panel use.
use quantick_chart::orderflow_layers::layer_facts;
use quantick_chart::pane_style::PaneStyle;
use quantick_chart::state::ChartState;
use quantick_chart::style::ChartStyle;
use quantick_chart::tick_membership::TickMembership;
use quantick_chart_interaction::pane_menu::LayerFact;
use quantick_drawings::{DrawingTool, Drawings};
use quantick_layers::{ChartLayer, LayerActions, LayerBlock, LayerEffect, LayerFacts};
use quantick_layers::{LayerSource, LayerState, LayerWrites, OrderflowSwitch, VisibilityWrite};
use quantick_orderflow::HeatmapConfig;
use quantick_sources::config::FeedCapabilities;
use quantick_stores::chart_layers::save;
use quantick_stores::footprint_presentation::PaneFootprint;
use quantick_stores::pane_style::PanePresentation;
use quantick_stores::workspace_files::WorkspaceFiles;
use std::collections::BTreeMap;

use crate::tool_rail::Tool;

/// The order-flow owner as the layer policy reaches it.
pub trait FlowLayers {
    /// The config every switch reads.
    fn config(&self) -> &HeatmapConfig;
    /// Move `switch` through the door its toolbar or menu uses.
    fn set_switch(&mut self, switch: OrderflowSwitch, on: bool);
    /// Put the saved tape switch back, as a restore does.
    fn restore_tape(&mut self, on: bool);
}

/// Whether `switch` stands on for `config`: the field its owner's door writes.
fn switch_on(config: &HeatmapConfig, switch: OrderflowSwitch) -> bool {
    match switch {
        OrderflowSwitch::Tape => config.lane_enabled(),
        OrderflowSwitch::TapeDepth => config.live_lane.show_depth,
        OrderflowSwitch::TapeBubbles => config.lane_aggressions_visible(),
        OrderflowSwitch::Depth => config.show_depth,
        OrderflowSwitch::Bubbles => config.show_aggressions,
        OrderflowSwitch::Marks => config.live_lane.show_marks,
        OrderflowSwitch::Legend => config.show_legend,
        OrderflowSwitch::Gaps => config.show_gaps,
        OrderflowSwitch::OverlapMerge => config.volume_dots.enabled,
        OrderflowSwitch::TapeOnly => config.live_lane.tape_only,
        // The request: whether the pane builds the native tape is
        // `HeatmapConfig::native_tape`, and the layer policy says why not.
        OrderflowSwitch::NativeTape => config.live_lane.native_tape,
        OrderflowSwitch::BboLines => config.live_lane.bbo_lines,
    }
}

/// The fields every layer answer reads, borrowed one by one so a menu can
/// hold them beside its own state while the pane lends both out.
pub struct PaneLayerRead<'a, F> {
    pub layers: &'a LayerState,
    pub orderflow: Option<&'a F>,
    pub state: &'a ChartState,
    pub footprint: &'a PaneFootprint,
    pub style: &'a PaneStyle,
    pub drawings: &'a Drawings<DrawingTool>,
}

impl<F> Clone for PaneLayerRead<'_, F> {
    fn clone(&self) -> Self {
        *self
    }
}
impl<F> Copy for PaneLayerRead<'_, F> {}

impl<F: FlowLayers> PaneLayerRead<'_, F> {
    pub fn facts(&self, capabilities: Option<FeedCapabilities>) -> LayerFacts {
        let tape = self.orderflow.map(F::config);
        LayerFacts {
            book_capture: capabilities.is_some_and(|value| value.book_capture),
            traded_volume: capabilities.is_some_and(|value| value.traded_volume),
            tick_bars: TickMembership::applies_to(self.state.spec()),
            native_candle_prices: self.state.tape_price_step().is_some()
                && self.state.tape_reference_price().is_some(),
            ..tape.map_or_else(LayerFacts::default, layer_facts)
        }
    }
    pub fn switched_on(&self, layer: ChartLayer, style: &ChartStyle) -> bool {
        (self.layers).switched_on(layer, |source| self.owner_on(source, style))
    }
    fn flow_on(&self, switch: OrderflowSwitch) -> bool {
        (self.orderflow).is_some_and(|owner| switch_on(owner.config(), switch))
    }
    fn owner_on(&self, source: LayerSource, style: &ChartStyle) -> bool {
        match source {
            LayerSource::Local => unreachable!("local switches are read by LayerState"),
            LayerSource::Orderflow(switch) => self.flow_on(switch),
            LayerSource::Footprint => self.footprint.visible,
            LayerSource::Grid => self.style.grid(style),
            LayerSource::TimeGrid => self.style.time_grid(style),
            LayerSource::Drawings => !self.drawings.all_hidden(),
        }
    }
    pub fn visible(&self, layer: ChartLayer, style: &ChartStyle) -> bool {
        LayerState::visible(layer, self.switched_on(layer, style), self.facts(None))
    }
    pub fn blocked(&self, layer: ChartLayer, capabilities: FeedCapabilities) -> Option<LayerBlock> {
        LayerState::blocked(layer, self.facts(Some(capabilities)))
    }
    pub fn effective(
        &self,
        layer: ChartLayer,
        requested: bool,
        capabilities: FeedCapabilities,
    ) -> bool {
        LayerState::effective(layer, requested, self.facts(Some(capabilities)))
    }
    pub fn projection_demand(&self) -> bool {
        (self.layers).projection_demand(|switch| self.flow_on(switch))
    }
    pub fn states(&self, style: &ChartStyle) -> BTreeMap<ChartLayer, bool> {
        let window_grid = style.canvas.grid_enabled;
        (self.layers).states(window_grid, |source| self.owner_on(source, style))
    }
    pub fn mask(&self, style: &ChartStyle) -> u32 {
        self.layers
            .requested_mask(|layer| self.switched_on(layer, style))
    }
    /// File the requested mask on `tab` when a switch moved since the last
    /// one filed, logging each flip, and save the states as the trader's.
    pub fn maintain(&self, files: &mut WorkspaceFiles, tab: u64, style: &ChartStyle) {
        let mask = self.mask(style);
        let Some(flipped) = files.layers_mut().observe(tab, mask) else {
            return;
        };
        for (slot, layer) in (self.layers.registry().layers().iter().enumerate())
            .filter(|(slot, _)| flipped & (1 << slot) != 0)
        {
            tracing::info!(target: "quantick::app", schema_version = 1_u8,
                event_code = "CHART_LAYER_SWITCHED", layer = layer.id(),
                on = mask & (1 << slot) != 0, action = "persist_switch",
                "a chart layer switch moved; recording it as the trader's choice");
        }
        save(files.chart_layers_path(), &self.states(style));
        // Preserve the existing best-effort save contract; retries are a separate policy change.
        files.layers_mut().record(mask);
    }
    /// One side's layer switches as a menu draws them, in registry order:
    /// the candles' (`on_tape == false`) or the tape's.
    pub fn rows(
        &self,
        on_tape: bool,
        capabilities: FeedCapabilities,
        style: &ChartStyle,
    ) -> Vec<LayerFact> {
        self.layers
            .registry()
            .layers()
            .iter()
            .copied()
            .filter(|layer| layer.on_tape() == on_tape)
            .map(|layer| self.row(layer, capabilities, style))
            .collect()
    }
    /// One layer's switch as a menu draws it: the answer to both questions a
    /// checkbox asks, read once.
    pub fn row(
        &self,
        layer: ChartLayer,
        capabilities: FeedCapabilities,
        style: &ChartStyle,
    ) -> LayerFact {
        LayerFact {
            layer,
            blocked: self.blocked(layer, capabilities),
            visible: self.visible(layer, style),
        }
    }
}

/// The fields a layer switch writes, borrowed one by one: the headless
/// policy and every feature owner a switch lands on.
pub struct PaneLayerWrite<'a, F> {
    pub pane: u64,
    pub layers: &'a mut LayerState,
    pub orderflow: Option<&'a mut F>,
    pub state: &'a ChartState,
    pub presentation: &'a mut PanePresentation,
    pub drawings: &'a mut Drawings<DrawingTool>,
}

impl<F: FlowLayers> LayerWrites for PaneLayerWrite<'_, F> {
    fn layers_mut(&mut self) -> &mut LayerState {
        self.layers
    }
    fn facts(&self) -> LayerFacts {
        self.read().facts(None)
    }
    fn apply(&mut self, effect: LayerEffect, actions: &mut LayerActions) {
        match effect.source {
            LayerSource::Local => unreachable!("local transitions are applied by LayerState"),
            LayerSource::Orderflow(switch) => {
                if let Some(owner) = self.orderflow.as_deref_mut() {
                    owner.set_switch(switch, effect.visible);
                }
            }
            LayerSource::Footprint => self.presentation.footprint.visible = effect.visible,
            LayerSource::Grid => {
                actions.grid = Some(effect.visible);
                actions.grid_pane = Some(self.pane);
            }
            LayerSource::TimeGrid => {
                actions.time_grid = Some(effect.visible);
                actions.grid_pane = Some(self.pane);
            }
            LayerSource::Drawings => match effect.write {
                VisibilityWrite::Change => self.drawings.set_all_hidden(!effect.visible),
                VisibilityWrite::Opening => self.drawings.open_all_hidden(!effect.visible),
            },
        }
    }
    fn restore_tape(&mut self, on: bool) {
        if let Some(tape) = self.orderflow.as_deref_mut() {
            tape.restore_tape(on);
        }
    }
}

impl<F: FlowLayers> PaneLayerWrite<'_, F> {
    fn read(&self) -> PaneLayerRead<'_, F> {
        PaneLayerRead {
            layers: self.layers,
            orderflow: self.orderflow.as_deref(),
            state: self.state,
            footprint: &self.presentation.footprint,
            style: &self.presentation.candles,
            drawings: self.drawings,
        }
    }
    /// Arming a tool brings back the layer it draws on.
    pub fn unhide_for_tool(&mut self, tool: Tool, style: &ChartStyle, actions: &mut LayerActions) {
        let layer = match tool {
            Tool::Crosshair => ChartLayer::Crosshair,
            Tool::Drawing(_) => ChartLayer::Drawings,
            Tool::Pointer => return,
        };
        if !self.read().visible(layer, style) {
            quantick_layers::set_visible(self, layer, true, actions);
        }
    }
}
