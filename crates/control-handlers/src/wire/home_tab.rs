//! Bring the Home tab forward, and put the market back. Presentation only: no
//! market, feed or worker changes, and nothing is saved.
use quantick_control::registry::IdempotencyPolicy;
use quantick_control_host::authority::{
    HOME_MODULE_ID, LAYOUT_PERMISSIONS, Posture, Spec, TRANSIENT,
};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::wire::scene::ActiveSurfaceDto;

const RESULT_MAX_BYTES: usize = 512;

/// Showing or leaving Home: transient, its answer capped at [`RESULT_MAX_BYTES`].
const BOUNDED: Posture = Posture {
    cost: RESULT_MAX_BYTES,
    ..TRANSIENT
};

pub const HOME_SHOW_CAPABILITY_ID: &str = "home.show";
pub const HOME_LEAVE_CAPABILITY_ID: &str = "home.leave";

#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct HomeShowInput {}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, JsonSchema)]
pub struct HomeShowResult {
    pub active_surface: ActiveSurfaceDto,
}

#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct HomeLeaveInput {}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, JsonSchema)]
pub struct HomeLeaveResult {
    pub active_surface: ActiveSurfaceDto,
}

pub const HOME_SHOW: Spec = Spec {
    id: HOME_SHOW_CAPABILITY_ID,
    module: HOME_MODULE_ID,
    title: "Show the Home tab",
    description: "Shows Home over the central canvas, as the first tab, Ctrl+1 and Ctrl+Shift+H do. Every market stays open and streaming behind it, and it works during a replay. Opening or activating a market leaves Home, as home.leave does. Control-plane writes keep targeting the active market while Home shows.",
    permissions: LAYOUT_PERMISSIONS,
    stale_input_safety: Some(
        "Showing Home twice is the same state, so a stale or repeated call can only show Home.",
    ),
    posture: BOUNDED,
    pagination: None,
};

pub const HOME_LEAVE: Spec = Spec {
    id: HOME_LEAVE_CAPABILITY_ID,
    module: HOME_MODULE_ID,
    title: "Leave the Home tab",
    description: "Puts the active market back on screen over Home, as its chip and Ctrl+Tab do. No market changes, and on a market already it does nothing.",
    permissions: LAYOUT_PERMISSIONS,
    stale_input_safety: Some(
        "Leaving Home twice is the same state, so a stale or repeated call can only show the active market.",
    ),
    posture: BOUNDED,
    pagination: None,
};

/// The scene names the surface on screen; `tab_strip.home` carries the bounds.
pub const READBACKS: &[crate::wire::readback::Readback] = &[
    crate::wire::readback::snapshot(
        HOME_SHOW_CAPABILITY_ID,
        IdempotencyPolicy::Optional,
        crate::wire::scene::CONTROLS_SCOPE_ID,
        "active_surface",
        "active_surface is home, and the tab_strip.home control is selected",
        &[crate::wire::readback::EVERY_OPTIONAL_TEST],
    ),
    crate::wire::readback::snapshot(
        HOME_LEAVE_CAPABILITY_ID,
        IdempotencyPolicy::Optional,
        crate::wire::scene::CONTROLS_SCOPE_ID,
        "active_surface",
        "active_surface is market, and the active market's panes are listed",
        &[crate::wire::readback::EVERY_OPTIONAL_TEST],
    ),
];

/// Published schemas of the home tab.
pub fn documents() -> Vec<(&'static str, serde_json::Value)> {
    use quantick_control::schema::generated_schema as schema;
    vec![
        ("home-show-input-v1.schema.json", schema::<HomeShowInput>()),
        (
            "home-show-result-v1.schema.json",
            schema::<HomeShowResult>(),
        ),
        (
            "home-leave-input-v1.schema.json",
            schema::<HomeLeaveInput>(),
        ),
        (
            "home-leave-result-v1.schema.json",
            schema::<HomeLeaveResult>(),
        ),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn additional_input_fields_are_rejected() {
        assert!(serde_json::from_value::<HomeShowInput>(serde_json::json!({})).is_ok());
        let extra = serde_json::json!({"tab_id": "1"});
        assert!(serde_json::from_value::<HomeShowInput>(extra.clone()).is_err());
        assert!(serde_json::from_value::<HomeLeaveInput>(serde_json::json!({})).is_ok());
        assert!(serde_json::from_value::<HomeLeaveInput>(extra).is_err());
    }
}
