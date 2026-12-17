//! Independent bubble magnification, applied after factual grouping and sizing.
use quantick_control::{
    error::ControlError,
    registry::IdempotencyPolicy,
    wire::{CanonicalDecimal, WireU64},
};
use quantick_control_host::authority::{DURABLE, LAYOUT_PERMISSIONS, Posture, Spec};
use quantick_orderflow::{MAX_BUBBLE_DISPLAY_SCALE, MIN_BUBBLE_DISPLAY_SCALE};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

pub const BUBBLE_SCALE_CAPABILITY_ID: &str = "orderflow.bubbles.size.set";

/// The addressed pane draws tick bars. Candle bubble size and tick spheres
/// need it; a refusal naming it is fixed by switching the pane to a tick
/// chart, never by retrying.
pub const TICK_CHART_PRECONDITION: &str = "orderflow.bubbles.tick_chart";
/// The addressed bubble display is drawing: the tape's bubbles for `tape`,
/// candle bubbles beside the candles for `candle`. Fixed by switching that
/// display on.
pub const DISPLAY_ACTIVE_PRECONDITION: &str = "orderflow.bubbles.display_active";

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum BubbleScaleTarget {
    Tape,
    Candle,
}

impl From<BubbleScaleTarget> for quantick_orderflow::BubbleScaleTarget {
    fn from(target: BubbleScaleTarget) -> Self {
        match target {
            BubbleScaleTarget::Tape => Self::Tape,
            BubbleScaleTarget::Candle => Self::Candle,
        }
    }
}

impl From<quantick_orderflow::BubbleScaleTarget> for BubbleScaleTarget {
    fn from(target: quantick_orderflow::BubbleScaleTarget) -> Self {
        match target {
            quantick_orderflow::BubbleScaleTarget::Tape => Self::Tape,
            quantick_orderflow::BubbleScaleTarget::Candle => Self::Candle,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct BubbleScaleInput {
    pub tab_id: WireU64,
    pub pane_id: WireU64,
    /// The Tape or tick-chart bubbles on the addressed pane.
    pub target: BubbleScaleTarget,
    /// Canonical decimal string from 0.25 through 3, inclusive. Multiplies
    /// final radii; "1" preserves the current appearance.
    pub scale: CanonicalDecimal,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct BubbleScaleResult {
    pub tab_id: WireU64,
    pub pane_id: WireU64,
    pub target: BubbleScaleTarget,
    /// The actual multiplier retained by the addressed display owner.
    pub scale: CanonicalDecimal,
    pub changed: bool,
}

impl BubbleScaleInput {
    pub fn validated_scale(&self) -> Result<f32, ControlError> {
        let invalid = || {
            ControlError::invalid_request(format!(
                "bubble scale must be finite and between {MIN_BUBBLE_DISPLAY_SCALE} and {MAX_BUBBLE_DISPLAY_SCALE}"
            ))
        };
        let value = self.scale.as_str().parse::<f64>().map_err(|_| invalid())?;
        quantick_orderflow::admitted_bubble_display_scale(value).ok_or_else(invalid)
    }

    pub fn result(self, scale: f32, changed: bool) -> Result<BubbleScaleResult, ControlError> {
        let scale = CanonicalDecimal::new(scale.to_string())
            .map_err(|error| ControlError::invalid_request(error.to_string()))?;
        Ok(BubbleScaleResult {
            tab_id: self.tab_id,
            pane_id: self.pane_id,
            target: self.target,
            scale,
            changed,
        })
    }
}

pub const BUBBLE_SCALE: Spec = Spec {
    id: BUBBLE_SCALE_CAPABILITY_ID,
    module: quantick_control_host::authority::ORDERFLOW_MODULE_ID,
    title: "Set bubble size",
    description: "Sets the independent radius multiplier for Tape or tick-chart bubbles on one pane. The target must already be active. One preserves its appearance; changing size preserves execution quantities, sides, membership, grouping, source positions and the other target's scale. The existing asset save switch governs persistence: saved for the displayed asset when enabled, otherwise retained for this pane's session.",
    permissions: LAYOUT_PERMISSIONS,
    stale_input_safety: Some(
        "Stable tab and pane IDs select the display owner. The result and orderflow.bubbles report the actual multiplier; repeating a value has no further effect.",
    ),
    posture: Posture {
        preconditions: &[
            (
                TICK_CHART_PRECONDITION,
                "Candle bubble size needs a pane that draws tick bars.",
            ),
            (
                DISPLAY_ACTIVE_PRECONDITION,
                "The target's bubbles are drawing: the tape's bubbles for tape, candle bubbles beside the candles (not Tape alone) for candle.",
            ),
        ],
        ..DURABLE
    },
    pagination: None,
};

pub const READBACKS: &[crate::readback::Readback] = &[crate::readback::snapshot(
    BUBBLE_SCALE_CAPABILITY_ID,
    IdempotencyPolicy::Optional,
    quantick_control_host::authority::ORDERFLOW_BUBBLES_SCOPE_ID,
    "tabs[].panes[].bubbles.display_scale",
    "the addressed pane reports independent tape and candle bubble radius multipliers",
    &[crate::readback::EVERY_OPTIONAL_TEST],
)
.replays_stateful()];

/// Published schemas of the bubble scale.
pub fn documents() -> Vec<(&'static str, serde_json::Value)> {
    use quantick_control::schema::generated_schema as schema;
    vec![
        (
            "orderflow-bubble-scale-input-v1.schema.json",
            schema::<BubbleScaleInput>(),
        ),
        (
            "orderflow-bubble-scale-result-v1.schema.json",
            schema::<BubbleScaleResult>(),
        ),
    ]
}

#[cfg(test)]
#[path = "bubble_scale_tests.rs"]
mod bubble_scale_tests;
