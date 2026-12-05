//! Optional opening-burst display scaling; execution facts remain unchanged.

use quantick_control::{registry::IdempotencyPolicy, wire::WireU64};
use quantick_control_host::authority::{DURABLE, LAYOUT_PERMISSIONS, Spec};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

pub const OPENING_SCALE_CAPABILITY_ID: &str = "orderflow.tape.opening_scale.set";

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum OpeningScaleTarget {
    #[default]
    Tape,
    Candle,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct OpeningScaleInput {
    pub tab_id: WireU64,
    pub pane_id: WireU64,
    /// Tape is the backward-compatible default; Candle has an independent
    /// transient FLOW preference, independent of the native Tape worker.
    #[serde(default)]
    pub target: OpeningScaleTarget,
    /// Tape excludes the first recorded 100 ms burst per UTC date and caps it.
    /// Candle excludes only the canonical first region's opening portion;
    /// its radius may grow uncapped while every other region sets the reference.
    pub ignore_opening_burst_in_scale: bool,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct OpeningScaleResult {
    pub tab_id: WireU64,
    pub pane_id: WireU64,
    /// Tape is the backward-compatible default; Candle has an independent
    /// transient FLOW preference, independent of the native Tape worker.
    #[serde(default)]
    pub target: OpeningScaleTarget,
    pub ignore_opening_burst_in_scale: bool,
    pub changed: bool,
}

impl OpeningScaleInput {
    pub fn result(self, changed: bool) -> OpeningScaleResult {
        OpeningScaleResult {
            tab_id: self.tab_id,
            pane_id: self.pane_id,
            target: self.target,
            ignore_opening_burst_in_scale: self.ignore_opening_burst_in_scale,
            changed,
        }
    }
}

pub const OPENING_SCALE: Spec = Spec {
    id: OPENING_SCALE_CAPABILITY_ID,
    module: quantick_control_host::authority::ORDERFLOW_MODULE_ID,
    title: "Set opening burst size reference",
    description: "Optionally changes opening calibration without changing executions, prices or grouping. The default target tape excludes the first recorded 100 ms burst per UTC date and caps its radius; it has no effect on a typed tape reference. Target candle requires active tick FLOW bubbles and has an independent pane preference. Both belong to the asset the pane shows (orderflow.bubbles names it): saved for it, and back whenever a tab shows it, while its save switch is on (asset.save_changes); off, the change lasts on this pane for the session only. Target candle: only the region containing the canonical first recorded execution per UTC date excludes its opening portion from the visible reference and may grow uncapped with area proportional to gross volume. Other first-window regions contribute their full volume. Offscreen or evicted anchors never transfer to visible regions. A frame with no ordinary reference uses an explicitly reported full-volume fallback. Both preferences default off; first recorded activity is not an exchange auction flag.",
    permissions: LAYOUT_PERMISSIONS,
    stale_input_safety: Some(
        "Stable tab and pane IDs are resolved before changing only a reversible display preference; the result and orderflow.bubbles report its actual value.",
    ),
    posture: DURABLE,
    pagination: None,
};

pub const READBACKS: &[crate::wire::readback::Readback] = &[crate::wire::readback::snapshot(
    OPENING_SCALE_CAPABILITY_ID,
    IdempotencyPolicy::Optional,
    quantick_control_host::authority::ORDERFLOW_BUBBLES_SCOPE_ID,
    "tabs[].panes[].opening_scale",
    "the addressed pane reports independent tape and candle opening-burst scaling preferences",
    &[crate::wire::readback::EVERY_OPTIONAL_TEST],
)
.replays(
    1,
    crate::wire::readback::Expect::Moves,
    r#"{"tab_id": {tab_id}, "pane_id": {pane_id}, "ignore_opening_burst_in_scale": true}"#,
)];

/// Published schemas of the opening scale.
pub fn documents() -> Vec<(&'static str, serde_json::Value)> {
    use quantick_control::schema::generated_schema as schema;
    vec![
        (
            "orderflow-opening-scale-input-v1.schema.json",
            schema::<OpeningScaleInput>(),
        ),
        (
            "orderflow-opening-scale-result-v1.schema.json",
            schema::<OpeningScaleResult>(),
        ),
    ]
}
