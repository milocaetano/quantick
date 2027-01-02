//! A chart pane's layer answers and switches, over the owner fields they read.
//!
//! Two views over the pane's layer fields, borrowed one by one:
//! [`PaneLayerRead`] answers, [`PaneLayerWrite`] switches. The pane lends
//! them out and keeps no layer policy of its own; the policy is
//! [`LayerState`]'s, every switch lands on the field that already owns it.
//! The order-flow owner is reached through [`FlowLayers`], its config door:
//! what each switch reads and writes is `quantick_chart::orderflow_layers`'.
use quantick_chart::orderflow_layers::{self as flow, layer_facts, switch_on, write_switch};
use quantick_chart::pane_style::PaneStyle;
use quantick_chart::state::ChartState;
use quantick_chart::style::ChartStyle;
use quantick_chart::tick_membership::TickMembership;
use quantick_chart_interaction::pane_menu::LayerFact;
use quantick_drawings::{DrawingTool, Drawings};
use quantick_layers::{
    ChartLayer, LayerActions, LayerBlock, LayerEffect, LayerFacts, blocks, in_recipe,
};
use quantick_layers::{LayerSource, LayerState, LayerWrites, OrderflowSwitch, VisibilityWrite};
use quantick_sources::config::FeedCapabilities;
use quantick_stores::chart_layers::save_switches;
use quantick_stores::footprint_presentation::PaneFootprint;
use quantick_stores::pane_style::PanePresentation;
use quantick_stores::workspace_files::WorkspaceFiles;
use quantick_workspace::workspace_book::DEFAULT_WORKSPACE;
use std::collections::BTreeMap;

use quantick_drawings::arming::Tool;

/// The order-flow owner as the layer policy reaches it: the config door.
pub use quantick_orderflow::ConfigDoor as FlowLayers;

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
    #[expect(
        clippy::unreachable,
        reason = "local switches are read by `LayerState`, never routed here"
    )]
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
    /// one filed, logging each flip, and write the flipped switches alone as
    /// what every chart opens with where its workspace names nothing. On a
    /// saved workspace a switch its recipe speaks for stays that workspace's.
    pub fn maintain(&self, files: &mut WorkspaceFiles, tab: u64, style: &ChartStyle) {
        let mask = self.mask(style);
        let Some(flipped) = files.layers_mut().observe(tab, mask) else {
            return;
        };
        let on_default = files.book().book().state_of(tab).0 == DEFAULT_WORKSPACE;
        let mut states = self.states(style);
        states.retain(|layer, _| on_default || !in_recipe(*layer));
        let mut filed = BTreeMap::new();
        for (slot, layer) in (self.layers.registry().layers().iter().enumerate())
            .filter(|(slot, _)| flipped & (1 << slot) != 0)
        {
            let own = states.remove(layer);
            tracing::info!(target: "quantick::app", schema_version = 1_u8,
                event_code = "CHART_LAYER_SWITCHED", layer = layer.id(),
                on = mask & (1 << slot) != 0,
                action = if own.is_some() { "persist_switch" } else { "keep_with_its_owner" },
                "a chart layer switch moved");
            filed.extend(own.map(|on| (*layer, on)));
        }
        if !filed.is_empty() {
            let _ = save_switches(files.chart_layers_path(), filed, self.layers.registry());
        }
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
            .filter(|layer| layer.on_tape() == on_tape && blocks::held_on(layer.id()).is_none())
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
    #[expect(
        clippy::unreachable,
        reason = "local transitions are applied by `LayerState`, never routed here"
    )]
    fn apply(&mut self, effect: LayerEffect, actions: &mut LayerActions) {
        match effect.source {
            LayerSource::Local => unreachable!("local transitions are applied by LayerState"),
            LayerSource::Orderflow(switch) => {
                if let Some(owner) = self.orderflow.as_deref_mut() {
                    owner.edit_config(&mut |config| write_switch(config, switch, effect.visible));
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
            tape.edit_config(&mut |config| flow::restore_tape(config, on));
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
