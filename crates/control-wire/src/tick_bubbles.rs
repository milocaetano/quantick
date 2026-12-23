//! A scoped tick-chart appearance operation; the tape retains its own settings.
use quantick_control::{
    registry::IdempotencyPolicy,
    wire::{CanonicalDecimal, WireU64},
};
use quantick_control_host::authority::{DURABLE, LAYOUT_PERMISSIONS, Posture};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// The feed config switches an asset mode on for the pane's asset
/// (`symbol_asset_modes`). Fixed in config, never by retrying.
pub const ASSET_MODE_PRECONDITION: &str = "orderflow.bubbles.asset_mode";

crate::define_capability! {
    pub const TICK_BUBBLES_CAPABILITY_ID: &str = "orderflow.bubbles.tick.set";
    input: struct TickBubblesInput {
        pub tab_id: WireU64,
        pub pane_id: WireU64,
        /// A name in orderflow.bubbles.tick_presets; null restores regional FLOW; never omitted.
        // Refused when omitted rather than read as null: null strips the pane's
        // tick spheres and, with the asset's save switch on, the saved look too.
        #[serde(deserialize_with = "Option::deserialize")]
        #[schemars(schema_with = "nullable_string")]
        pub preset: Option<String>,
        /// Divide the preset's zoom regions at the peaks of their volume profile
        /// (true) or not (false); omitted keeps the preset's own. Needs a preset.
        // Peak spheres are gone and a call that sends this is refused. Version 1
        // published the field, so its schema stays as released, word for word.
        #[serde(default, deserialize_with = "refuse_peak_spheres", skip_serializing_if = "Option::is_none")]
        pub peak_spheres: Option<bool>,
        /// Sphere fill opacity, a canonical decimal from 0.05 to 1; omitted keeps
        /// the preset's own. Needs a preset.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[schemars(extend("x-unit" = "ratio"))]
        pub opacity: Option<CanonicalDecimal>,
    },
    result: struct TickBubblesResult {
        pub tab_id: WireU64,
        pub pane_id: WireU64,
        pub changed: bool,
        pub tick_bubbles: Option<TickBubblesSnapshot>,
    },
    spec: TICK_BUBBLES = {
        module: quantick_control_host::authority::ORDERFLOW_MODULE_ID,
        title: "Set tick chart sphere preset",
        description: "Applies only a named tick-chart sphere calibration to a tick pane whose asset the feed config switches an asset mode on for (symbol_asset_modes). Read available names from orderflow.bubbles.tick_presets. A null preset restores regional FLOW on any pane, whatever put the spheres on. Optional opacity tunes the named preset as the settings panel does (omitted keeps what the pane wears of that preset, else the preset's own; refused with a null preset). Tape sizing, colors, grouping and source settings are preserved. Changes follow the asset save switch and are read back in orderflow.bubbles.tick_bubbles. The Bubbles layer must be enabled to draw the selected style.",
        permissions: LAYOUT_PERMISSIONS,
        stale_input_safety: Some(
            "Stable tab and pane IDs and preset names are validated, and one rule shared with the settings picker (a tick chart and the asset's config mode) is asked, before any edit. Repeating a selection is a no-op.",
        ),
        posture: Posture {
            preconditions: &[
                (
                    crate::bubble_scale::TICK_CHART_PRECONDITION,
                    "A named preset needs a pane that draws tick bars; null needs nothing.",
                ),
                (
                    ASSET_MODE_PRECONDITION,
                    "A named preset needs the feed config to switch an asset mode on for the pane's asset (symbol_asset_modes); null needs nothing.",
                ),
            ],
            ..DURABLE
        },
    },
    readbacks: [
        crate::readback::snapshot(
            TICK_BUBBLES_CAPABILITY_ID,
            IdempotencyPolicy::Optional,
            quantick_control_host::authority::ORDERFLOW_BUBBLES_SCOPE_ID,
            "tabs[].panes[].bubbles.tick_bubbles",
            "the addressed pane reports the selected tick sphere calibration independently of the tape",
            &[crate::readback::EVERY_OPTIONAL_TEST],
        )
        .replays_stateful(),
    ],
    documents: [],
}

/// Refuse the removed switch as a name this call does not know.
fn refuse_peak_spheres<'de, D: serde::Deserializer<'de>>(_: D) -> Result<Option<bool>, D::Error> {
    let known = &["tab_id", "pane_id", "preset", "opacity"];
    Err(serde::de::Error::unknown_field("peak_spheres", known))
}

/// A string or null that has to be present: `Option<String>` alone reads
/// as optional to both serde and schemars.
fn nullable_string(_: &mut schemars::SchemaGenerator) -> schemars::Schema {
    schemars::json_schema!({"type": ["string", "null"]})
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct TickBubblesSnapshot {
    /// Full-radius quantity in fixed mode; configured floor in visible-max mode.
    pub reference_quantity: String,
    #[serde(default)]
    pub reference_mode: TickBubbleReferenceMode,
    /// Present when final visible quantities and the current camera size the spheres.
    #[serde(default)]
    pub viewport_scale: Option<ViewportBubbleScaleSnapshot>,
    /// Spheres merge inside whole candles chosen by the zoom, not one second
    /// of market time; the frame's `region_candles` says how many. True
    /// whenever `peak_spheres` is, which divides those same regions.
    #[serde(default)]
    pub zoom_regions: bool,
    /// Each zoom region is divided at the peaks of its volume-by-price
    /// profile: one sphere per peak, sized by rank among the spheres in view.
    // Always false since peak spheres were removed; published as released.
    #[serde(default)]
    pub peak_spheres: bool,
    pub max_radius: String,
    pub label_min_radius: String,
    pub opacity: String,
}

#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum TickBubbleReferenceMode {
    #[default]
    Fixed,
    VisibleMax,
}

impl From<quantick_orderflow::TickBubbleStyle> for TickBubblesSnapshot {
    fn from(style: quantick_orderflow::TickBubbleStyle) -> Self {
        Self {
            reference_quantity: style.reference_quantity.to_string(),
            reference_mode: TickBubbleReferenceMode::VisibleMax,
            viewport_scale: style.viewport_scale.map(Into::into),
            zoom_regions: style.zoom_regions,
            peak_spheres: false,
            max_radius: style.max_radius.to_string(),
            label_min_radius: style.label_min_radius.to_string(),
            opacity: style.opacity.to_string(),
        }
    }
}

/// Optional drawing calibration; factual grouping uses its existing settings.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ViewportBubbleScaleSnapshot {
    /// Bars on candles; milliseconds on native Tape.
    pub x_units_per_pixel: String,
    pub price_units_per_pixel: String,
}

impl From<quantick_orderflow::ViewportBubbleScale> for ViewportBubbleScaleSnapshot {
    fn from(scale: quantick_orderflow::ViewportBubbleScale) -> Self {
        Self {
            x_units_per_pixel: scale.x_units_per_pixel.to_string(),
            price_units_per_pixel: scale.price_units_per_pixel.to_string(),
        }
    }
}

#[cfg(test)]
#[path = "tick_bubbles_tests.rs"]
mod tick_bubbles_tests;
