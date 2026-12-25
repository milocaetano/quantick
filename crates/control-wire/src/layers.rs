//! Layer discovery and visibility actions over the same catalog used by pane menus.

use quantick_control::wire::WireU64;
use quantick_control_host::authority::{DURABLE, LAYOUT_PERMISSIONS, Spec};

use schemars::JsonSchema;

use crate::command::{CommandId, Invoke};
use crate::readback::{EVERY_OPTIONAL_TEST, Readback, journal};
use quantick_control::registry::IdempotencyPolicy::Optional;
use serde::{Deserialize, Serialize};

pub const SCOPE_ID: &str = "layers.visibility";

/// The visibility call as the registry lists it.
pub const SET_VISIBILITY: Spec = Spec {
    id: SET_VISIBILITY_CAPABILITY_ID,
    module: MODULE_ID,
    title: "Set chart layer visibility",
    description: "Sets an existing registered display switch on a stable pane ID through the same operation as the menu; grid affects only the addressed pane. A switch whose persistence is orderflow_preset belongs to the asset the pane shows and is saved only while that asset's save switch is on (orderflow.bubbles asset.save_changes); a chart_layers switch made on the Default workspace is what every chart opens with, and on any other workspace is that workspace's edit, except the drawings switch, saved for every chart.",
    permissions: LAYOUT_PERMISSIONS,
    stale_input_safety: Some(
        "Stable tab and pane IDs are resolved before mutation; a stale requested visibility affects display only, and the result names its actual scope.",
    ),
    posture: DURABLE,
    pagination: None,
};

pub const SET_VISIBILITY_CAPABILITY_ID: &str = "layers.visibility.set";
/// `layers.visibility.set` by name, with the input it decodes.
pub const SET_VISIBILITY_COMMAND: CommandId<SetVisibilityInput> =
    CommandId::new(SET_VISIBILITY_CAPABILITY_ID);

pub const EVENT_KIND: &str = "layers.visibility.set";

pub const MODULE_ID: &str = "layers";

/// A bounded snapshot; omitted panes are explicit and can still be targeted by ID.
pub const MAX_SNAPSHOT_PANES: usize = 64;

#[derive(Debug, Clone, Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SetVisibilityInput {
    pub tab_id: WireU64,
    /// Stable identity from chart.summary, never a position that a pane move can change.
    pub pane_id: WireU64,
    #[schemars(length(min = 1, max = quantick_layers::MAX_LAYER_ID_BYTES))]
    pub layer_id: String,
    pub visible: bool,
}

/// The `layers.visibility.set` call that switches `layer` of pane `pane_id` on
/// tab `tab_id` to `visible`.
#[must_use]
pub fn layer_call(
    (tab_id, pane_id): (u64, u64),
    layer: quantick_layers::ChartLayer,
    visible: bool,
) -> Invoke {
    let input = SetVisibilityInput {
        tab_id: WireU64::new(tab_id),
        pane_id: WireU64::new(pane_id),
        layer_id: layer.id().to_owned(),
        visible,
    };
    Invoke::new(SET_VISIBILITY_COMMAND, &input)
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct LayerSnapshot {
    pub id: String,
    pub label: String,
    pub scope: String,
    /// Where the switch is kept: `chart_layers`, the chart-layers file every
    /// market shares; `orderflow_preset`, the bubble settings of the asset
    /// the pane shows — saved only while that asset's save switch is on
    /// (`orderflow.bubbles` reports it as `asset.save_changes`).
    pub persistence: String,
    pub requested: bool,
    /// Visibility eligible under current layer policy; no pixel geometry is claimed.
    pub effective: bool,
    pub blocked_reason: Option<String>,
}

impl LayerSnapshot {
    pub fn from_policy(
        layer: quantick_layers::ChartLayer,
        requested: bool,
        facts: quantick_layers::LayerFacts,
    ) -> Self {
        use quantick_layers::{LayerScope, LayerState, Persistence};
        Self {
            id: layer.id().to_owned(),
            label: layer.label().to_owned(),
            scope: match layer.0.scope {
                LayerScope::Window => "window",
                LayerScope::Pane => "pane",
                LayerScope::FlowPane => "flow_pane",
            }
            .to_owned(),
            persistence: if layer.0.source == quantick_layers::LayerSource::Grid {
                "workspace"
            } else {
                match layer.0.persistence {
                    Persistence::Layers => "chart_layers",
                    Persistence::OrderflowPreset => "orderflow_preset",
                    Persistence::ChartStyle => "workspace",
                }
            }
            .to_owned(),
            requested,
            effective: LayerState::effective(layer, requested, facts),
            blocked_reason: LayerState::blocked(layer, facts).map(|block| block.code.to_owned()),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct PaneLayersSnapshot {
    pub tab_id: WireU64,
    pub pane_id: WireU64,
    #[schemars(length(max = quantick_layers::MAX_LAYERS))]
    pub layers: Vec<LayerSnapshot>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct LayersSnapshot {
    #[schemars(length(max = MAX_SNAPSHOT_PANES))]
    pub panes: Vec<PaneLayersSnapshot>,
    pub omitted_panes: WireU64,
}

#[derive(Debug, Clone, Serialize, JsonSchema)]
pub struct VisibilityResult {
    pub tab_id: WireU64,
    pub pane_id: WireU64,
    pub layer: LayerSnapshot,
    pub changed: bool,
}

/// How a client reconciles an interrupted layer switch.
///
/// `retry_matrix` joins every family's rows into one table; a row belongs
/// here, beside the capability it reconciles.
pub const READBACKS: &[Readback] = &[journal(
    "layers.visibility.set",
    Optional,
    EVENT_KIND,
    "payload.result",
    "an event after the pre-call cursor matches connection_id and request_id, stable tab/pane IDs, layer ID and requested boolean; emitted even for a no-op, including panes omitted from the bounded snapshot; a retention gap leaves the outcome unknown",
    &[EVERY_OPTIONAL_TEST],
).replays_stateful()];
