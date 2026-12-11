//! The depth heatmap's look, as the settings panel's opacity and
//! quiet-liquidity sliders set it: how opaque the heat is and the exponent
//! its colour curve reads intensity through.

use quantick_control::{
    registry::IdempotencyPolicy,
    wire::{CanonicalDecimal, WireU64},
};
use quantick_control_host::authority::{LAYOUT_PERMISSIONS, Spec, TRANSIENT};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::wire::readback::{EVERY_OPTIONAL_TEST, Expect, Readback, snapshot};

pub const HEATMAP_LOOK_SET_CAPABILITY_ID: &str = "orderflow.heatmap.look.set";

/// `crate::orderflow::HEATMAP_SCOPE_ID`, the scope that reads the look back,
/// spelled here so the wire module does not import its handler family.
const HEATMAP_SCOPE: &str = "orderflow.heatmap";

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct HeatmapLookSetInput {
    pub tab_id: WireU64,
    pub pane_id: WireU64,
    /// The heat's maximum opacity, 0 through 1; left out, kept.
    #[serde(default)]
    #[schemars(extend("x-unit" = "ratio"))]
    pub opacity: Option<CanonicalDecimal>,
    /// The colour curve's exponent, 0.1 through 5: below 1 lifts quiet
    /// liquidity up the ramp, above 1 sinks it; left out, kept.
    #[serde(default)]
    #[schemars(extend("x-unit" = "ratio"))]
    pub gamma: Option<CanonicalDecimal>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct HeatmapLookSetResult {
    pub tab_id: WireU64,
    pub pane_id: WireU64,
    /// The opacity kept, after the range clamp.
    #[schemars(extend("x-unit" = "ratio"))]
    pub opacity: CanonicalDecimal,
    /// The gamma kept, after the range clamp.
    #[schemars(extend("x-unit" = "ratio"))]
    pub gamma: CanonicalDecimal,
    pub changed: bool,
}

pub const HEATMAP_LOOK_SET: Spec = Spec {
    id: HEATMAP_LOOK_SET_CAPABILITY_ID,
    module: quantick_control_host::authority::ORDERFLOW_MODULE_ID,
    title: "Set the depth heatmap's opacity and gamma",
    description: "Sets a flow pane's depth heat look, as the order-flow settings panel's opacity and quiet-liquidity sliders do: opacity is the heat's maximum opacity, 0 through 1; gamma is the exponent the colour curve reads intensity through, 0.1 through 5, where below 1 lifts quiet liquidity up the ramp and above 1 sinks it. A value left out is kept; one out of range is clamped, and the result reports the values kept. Presentation only: the book, its capture and its history are untouched. Lasts for the session.",
    permissions: LAYOUT_PERMISSIONS,
    stale_input_safety: Some(
        "Stable tab and pane IDs select the pane; repeating a look has no further effect, and the result and orderflow.heatmap report the values kept.",
    ),
    posture: TRANSIENT,
    pagination: None,
};

pub const READBACKS: &[Readback] = &[snapshot(
    HEATMAP_LOOK_SET_CAPABILITY_ID,
    IdempotencyPolicy::Optional,
    HEATMAP_SCOPE,
    "tabs[].panes[].heatmap.opacity, tabs[].panes[].heatmap.gamma",
    "the addressed pane reports the opacity and gamma kept",
    &[
        "the_look_is_set_clamped_read_back_and_refused_without_a_view",
        EVERY_OPTIONAL_TEST,
    ],
)
.replays(
    1,
    Expect::Moves,
    r#"{"tab_id": {tab_id}, "pane_id": {pane_id}, "gamma": "1.5"}"#,
)];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_readback_scope_is_the_heatmap_scope() {
        assert_eq!(HEATMAP_SCOPE, crate::orderflow::HEATMAP_SCOPE_ID);
    }

    #[test]
    fn the_wire_takes_either_value_and_nothing_else() {
        for text in [
            r#"{"tab_id":"1","pane_id":"0"}"#,
            r#"{"tab_id":"1","pane_id":"0","opacity":"0.5"}"#,
            r#"{"tab_id":"1","pane_id":"0","gamma":"1.2","opacity":"1"}"#,
        ] {
            assert!(
                serde_json::from_str::<HeatmapLookSetInput>(text).is_ok(),
                "{text}"
            );
        }
        for bad in [
            r#"{"tab_id":"1","pane_id":"0","gamma":1.2}"#,
            r#"{"tab_id":"1","pane_id":"0","gamma":"01.2"}"#,
            r#"{"tab_id":"1","pane_id":"0","contrast":"1"}"#,
            r#"{"pane_id":"0","gamma":"1"}"#,
        ] {
            assert!(
                serde_json::from_str::<HeatmapLookSetInput>(bad).is_err(),
                "{bad}"
            );
        }
    }
}
