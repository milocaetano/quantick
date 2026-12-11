//! Whether a pane's price-axis drag may flip the chart, as a named call.
//!
//! The price axis menu's "Flip on drag" row and
//! `chart.price_axis.flip_on_drag.set` switch the same choice of one pane.
//! It is a workspace edit: the tab's workspace keeps it for that pane, so it
//! marks the tab's workspace copy edited as any other recipe edit does.

use quantick_control::{registry::IdempotencyPolicy, wire::WireU64};
use quantick_control_host::authority::{DURABLE, LAYOUT_PERMISSIONS, Spec};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::wire::chart::{MODULE_ID, SCOPE_ID};
use crate::wire::readback::{EVERY_OPTIONAL_TEST, Expect, Readback, snapshot};

pub const PRICE_AXIS_FLIP_CAPABILITY_ID: &str = "chart.price_axis.flip_on_drag.set";

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct PriceAxisFlipInput {
    /// The tab, as `chart.summary` lists it.
    pub tab_id: WireU64,
    /// A pane on that tab, as `chart.summary` lists it: the choice is that
    /// pane's alone.
    pub pane_id: WireU64,
    /// `true` lets an expanding drag on the price axis turn the chart upside
    /// down once the bars flatten; `false` makes the drag a plain zoom.
    pub on: bool,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct PriceAxisFlipResult {
    pub tab_id: WireU64,
    pub pane_id: WireU64,
    /// The pane's choice as it stands after the call.
    pub on: bool,
    /// Whether the call moved it; `false` when it already stood there.
    pub changed: bool,
}

impl PriceAxisFlipInput {
    /// What the call answers once the pane's choice stands as asked.
    #[must_use]
    pub fn result(&self, changed: bool) -> PriceAxisFlipResult {
        PriceAxisFlipResult {
            tab_id: self.tab_id,
            pane_id: self.pane_id,
            on: self.on,
            changed,
        }
    }
}

pub const PRICE_AXIS_FLIP: Spec = Spec {
    id: PRICE_AXIS_FLIP_CAPABILITY_ID,
    module: MODULE_ID,
    title: "Let a pane's price-axis drag flip the chart",
    description: "Switches whether an expanding drag on one pane's price axis turns the chart upside down once the bars flatten. Off, the drag only squeezes the scale, so the chart zooms far out (e.g. to see resting liquidity) without flipping; the Inverted chart choice and the wheel are unchanged. A workspace edit: the tab's workspace keeps it for that pane, and changing it marks the workspace copy edited. The price axis menu's Flip on drag row makes the same change. Off by default on the flow (order-flow) pane, on elsewhere.",
    permissions: LAYOUT_PERMISSIONS,
    stale_input_safety: Some(
        "Stable tab and pane IDs name one pane before anything changes; setting the value it already has changes nothing, and chart.summary reports it as viewport.price_axis_flip_on_drag.",
    ),
    posture: DURABLE,
    pagination: None,
};

pub const READBACKS: &[Readback] = &[snapshot(
    PRICE_AXIS_FLIP_CAPABILITY_ID,
    IdempotencyPolicy::Optional,
    SCOPE_ID,
    "panes[].viewport.price_axis_flip_on_drag",
    "the addressed pane reports the requested price_axis_flip_on_drag; the tab's other panes keep theirs",
    &[
        EVERY_OPTIONAL_TEST,
        "the_flip_call_switches_the_addressed_pane_alone_and_answers_what_stands",
    ],
)
.replays(
    1,
    Expect::Moves,
    r#"{"tab_id": {tab_id}, "pane_id": {pane_id}, "on": true}"#,
)];

/// The documents this module publishes, as `(file name, schema)`.
#[must_use]
pub fn documents() -> Vec<(&'static str, serde_json::Value)> {
    use quantick_control::schema::generated_schema as schema;
    vec![
        (
            "chart-price-axis-flip-on-drag-input-v1.schema.json",
            schema::<PriceAxisFlipInput>(),
        ),
        (
            "chart-price-axis-flip-on-drag-result-v1.schema.json",
            schema::<PriceAxisFlipResult>(),
        ),
    ]
}
