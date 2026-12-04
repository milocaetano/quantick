//! Requested layer state and the effective-visibility policy over caller-supplied facts.
use crate::{ChartLayer, LayerBlock, LayerRegistry, LayerScope, LayerSource, OrderflowSwitch};
use crate::{Requirement, blocks};
use std::collections::BTreeMap;

/// Facts needed by policy, supplied by the caller; no clock or feature state is owned here.
#[derive(Debug, Default, Clone, Copy)]
pub struct LayerFacts {
    pub flow_pane: bool,
    pub tape_on: bool,
    pub tape_only: bool,
    /// The tape is the native tape, beside the candles or alone.
    pub native_tape: bool,
    /// The pane keys its prints as volume dots, which the native tape is.
    pub volume_dots: bool,
    pub book_capture: bool,
    pub traded_volume: bool,
    pub capture_enabled: bool,
    pub depth_visible: bool,
    pub tick_bars: bool,
    pub native_candle_prices: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LayerEffect {
    pub source: LayerSource,
    pub visible: bool,
    pub write: VisibilityWrite,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VisibilityWrite {
    Change,
    /// Establish an opening baseline, not an undoable user operation.
    Opening,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LayerError {
    UnknownLayer,
}

/// Only otherwise unowned requested switches live here. Delegated switches
/// return effects and are read from the authoritative feature on every query.
#[derive(Debug, Clone)]
pub struct LayerState {
    registry: LayerRegistry,
    requested: u32,
}

impl Default for LayerState {
    fn default() -> Self {
        Self::new(LayerRegistry::default())
    }
}

impl LayerState {
    pub fn new(registry: LayerRegistry) -> Self {
        let requested = registry
            .layers()
            .iter()
            .enumerate()
            .filter(|(_, layer)| layer.0.source == LayerSource::Local && layer.0.default_on)
            .fold(0, |mask, (slot, _)| mask | (1u32 << slot));
        Self {
            registry,
            requested,
        }
    }
    pub fn registry(&self) -> &LayerRegistry {
        &self.registry
    }
    /// Supported introspection for diagnostics and independent consumer tests.
    /// Bits describe only locally owned requested switches, in this state's
    /// registry order; they are not stable persisted IDs and cannot be compared
    /// across differently ordered registries. External owners are not mirrored.
    pub fn local_mask(&self) -> u32 {
        self.requested
    }
    pub fn requested(&self, layer: ChartLayer) -> bool {
        self.registry
            .bit(layer)
            .is_some_and(|bit| self.requested & bit != 0)
    }
    pub fn set(
        &mut self,
        layer: ChartLayer,
        visible: bool,
    ) -> Result<Option<LayerEffect>, LayerError> {
        let Some(bit) = self.registry.bit(layer) else {
            return Err(LayerError::UnknownLayer);
        };
        if layer.0.source != LayerSource::Local {
            return Ok(Some(LayerEffect {
                source: layer.0.source,
                visible,
                write: VisibilityWrite::Change,
            }));
        }
        if visible {
            self.requested |= bit;
        } else {
            self.requested &= !bit;
        }
        Ok(None)
    }
    /// Inherit a new pane's opening view without taking ownership of preset
    /// state, window-wide state, or the external owner's undo history.
    pub fn initialize(
        &mut self,
        layer: ChartLayer,
        visible: bool,
        facts: LayerFacts,
    ) -> Result<Option<LayerEffect>, LayerError> {
        if !self.registry.contains(layer) {
            return Err(LayerError::UnknownLayer);
        }
        if !layer.persisted() || !Self::restorable(layer, facts) {
            return Ok(None);
        }
        Ok(self.set(layer, visible)?.map(|mut effect| {
            effect.write = VisibilityWrite::Opening;
            effect
        }))
    }
    pub fn draws(layer: ChartLayer, facts: LayerFacts) -> bool {
        layer.0.scope != LayerScope::FlowPane || facts.flow_pane
    }
    /// Existing switch readback: tape switches retain their answer when the
    /// tape is off; only depth visibility also reflects capture being enabled.
    pub fn visible(layer: ChartLayer, requested: bool, facts: LayerFacts) -> bool {
        requested
            && Self::draws(layer, facts)
            && (!layer.0.capture_gates_visibility || facts.capture_enabled)
    }
    pub fn effective(layer: ChartLayer, requested: bool, facts: LayerFacts) -> bool {
        Self::visible(layer, requested, facts) && Self::blocked(layer, facts).is_none()
    }
    pub fn blocked(layer: ChartLayer, facts: LayerFacts) -> Option<LayerBlock> {
        if !Self::draws(layer, facts) {
            return Some(blocks::WRONG_PANE);
        }
        if facts.tape_only
            && [
                ChartLayer::Footprint,
                ChartLayer::Drawings,
                ChartLayer::TradePaint,
                ChartLayer::Heatmap,
                ChartLayer::Bubbles,
                ChartLayer::CandleAggression,
            ]
            .contains(&layer)
        {
            return Some(blocks::TAPE_ONLY_CANDLES);
        }
        // Tape only draws the native tape whatever the switch says, so the
        // switch has nothing to change there.
        if layer == ChartLayer::NativeTape && facts.tape_only {
            return Some(blocks::TAPE_ONLY_DRAWS_NATIVE_TAPE);
        }
        if layer.0.needs_tape && !facts.tape_on {
            return Some(blocks::TAPE_OFF);
        }
        if layer == ChartLayer::NativeTape && !facts.volume_dots {
            return Some(blocks::NATIVE_TAPE_NEEDS_VOLUME_DOTS);
        }
        let missing = match layer.0.requirement {
            Requirement::None => None,
            Requirement::Book => (!facts.book_capture).then_some(blocks::NO_BOOK),
            Requirement::Volume => (!facts.traded_volume).then_some(blocks::NO_TRADED_VOLUME),
            Requirement::BookOrVolume => (!facts.book_capture && !facts.traded_volume)
                .then_some(blocks::NO_BOOK_AND_NO_VOLUME),
        };
        missing
            .or_else(|| {
                crate::candle_aggression::draws_summary(layer, facts)
                    .then(|| crate::candle_aggression::blocked(facts))
                    .flatten()
            })
            .or_else(|| {
                (layer.0.needs_depth && !facts.depth_visible).then_some(blocks::DEPTH_MAP_HIDDEN)
            })
    }
    pub fn restorable(layer: ChartLayer, facts: LayerFacts) -> bool {
        layer.0.scope != LayerScope::Window && Self::draws(layer, facts)
    }
    pub fn requested_mask(&self, mut read: impl FnMut(ChartLayer) -> bool) -> u32 {
        self.registry
            .layers()
            .iter()
            .copied()
            .enumerate()
            .filter(|(_, layer)| layer.persisted() && read(*layer))
            .fold(0, |mask, (slot, _)| mask | (1u32 << slot))
    }
    /// A layer's switch: a local one from this state, a delegated one from
    /// `owner`, which is never asked about [`LayerSource::Local`].
    pub fn switched_on(&self, layer: ChartLayer, owner: impl FnOnce(LayerSource) -> bool) -> bool {
        match layer.0.source {
            LayerSource::Local => self.requested(layer),
            source => owner(source),
        }
    }
    /// The persisted layers' switches, as a layer document stores them. The
    /// grid reads `window_grid`, the window's switch, never a pane override.
    pub fn states(
        &self,
        window_grid: bool,
        mut owner: impl FnMut(LayerSource) -> bool,
    ) -> BTreeMap<ChartLayer, bool> {
        self.registry
            .layers()
            .iter()
            .copied()
            .filter(|layer| layer.persisted())
            .map(|layer| match layer {
                ChartLayer::Grid => (layer, window_grid),
                _ => (layer, self.switched_on(layer, &mut owner)),
            })
            .collect()
    }
    /// Whether a switched-on layer asks for the order-flow projection; only
    /// local and order-flow switches can, read from `flow` for the latter.
    pub fn projection_demand(&self, mut flow: impl FnMut(OrderflowSwitch) -> bool) -> bool {
        self.registry.layers().iter().copied().any(|layer| {
            layer.0.projection_demand
                && match layer.0.source {
                    LayerSource::Local => self.requested(layer),
                    LayerSource::Orderflow(switch) => flow(switch),
                    _ => false,
                }
        })
    }
}
