//! The depth heatmap's look, as the L2 settings set it: its colours, whether
//! the live tape averages it, how opaque it is and the exponent its colour
//! curve reads intensity through.

use quantick_control::{
    registry::IdempotencyPolicy,
    wire::{CanonicalDecimal, WireU64},
};
use quantick_control_host::authority::{LAYOUT_PERMISSIONS, TRANSIENT};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::readback::{EVERY_OPTIONAL_TEST, Expect, snapshot};

/// `quantick_control_handlers::orderflow::HEATMAP_SCOPE_ID`, the scope that
/// reads the look back, spelled here so the wire crate does not import its
/// handler family (the handler's tests pin the two equal).
pub const HEATMAP_SCOPE: &str = "orderflow.heatmap";

/// The heat colours an asset wears.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum HeatColoursChoice {
    /// Navy ground, cream walls.
    Bluish,
    /// The palette's own ramp, blue through green and orange.
    Colourful,
    /// No choice: what the app config reads the asset in, bluish by default.
    Config,
}

/// How the live tape shows its book; the held tape and the candles always
/// show exact levels.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum HeatModelChoice {
    /// Every level as it stood.
    Detailed,
    /// Each level averaged over time.
    Smoothed,
}

crate::define_capability! {
    pub const HEATMAP_LOOK_SET_CAPABILITY_ID: &str = "orderflow.heatmap.look.set";
    input: #[derive(Eq)] struct HeatmapLookSetInput {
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
        /// The heat's colours; left out, kept.
        #[serde(default)]
        pub colours: Option<HeatColoursChoice>,
        /// Exact or averaged levels on the live tape; left out, kept.
        #[serde(default)]
        pub model: Option<HeatModelChoice>,
    },
    result: #[derive(Eq)] struct HeatmapLookSetResult {
        pub tab_id: WireU64,
        pub pane_id: WireU64,
        /// The opacity kept, after the range clamp.
        #[schemars(extend("x-unit" = "ratio"))]
        pub opacity: CanonicalDecimal,
        /// The gamma kept, after the range clamp.
        #[schemars(extend("x-unit" = "ratio"))]
        pub gamma: CanonicalDecimal,
        /// The colours chosen; `config` when none are.
        pub colours: HeatColoursChoice,
        pub model: HeatModelChoice,
        pub changed: bool,
    },
    spec: HEATMAP_LOOK_SET = {
        module: quantick_control_host::authority::ORDERFLOW_MODULE_ID,
        title: "Set the depth heatmap's look",
        description: "Sets a flow pane's depth heat look, as the L2 settings do. colours is bluish, colourful, or config to drop the choice; model is detailed (exact levels) or smoothed (levels averaged over time on the live tape only); both are kept for the pane's asset, on every pane showing it, while the asset saves its changes. opacity is the heat's maximum opacity, 0 through 1; gamma is the exponent the colour curve reads intensity through, 0.1 through 5, where below 1 lifts quiet liquidity up the ramp and above 1 sinks it; both last for the session. A value left out is kept; an opacity or gamma out of range is clamped, and the result reports the values kept. Presentation only: the book, its capture and its history are untouched.",
        permissions: LAYOUT_PERMISSIONS,
        stale_input_safety: Some(
            "Stable tab and pane IDs select the pane; repeating a look has no further effect, and the result and orderflow.heatmap report the values kept.",
        ),
        posture: TRANSIENT,
    },
    readbacks: [snapshot(
        HEATMAP_LOOK_SET_CAPABILITY_ID,
        IdempotencyPolicy::Optional,
        HEATMAP_SCOPE,
        "tabs[].panes[].heatmap.opacity, tabs[].panes[].heatmap.gamma, tabs[].panes[].heatmap.colours_choice, tabs[].panes[].heatmap.model",
        "the addressed pane reports the look kept",
        &[
            "the_look_is_set_clamped_read_back_and_refused_without_a_view",
            EVERY_OPTIONAL_TEST,
        ],
    )
    .replays(
        1,
        Expect::Moves,
        r#"{"tab_id": {tab_id}, "pane_id": {pane_id}, "gamma": "1.5"}"#,
    )],
    documents: [],
}

#[cfg(test)]
#[path = "heatmap_look_set_tests.rs"]
mod heatmap_look_set_tests;
