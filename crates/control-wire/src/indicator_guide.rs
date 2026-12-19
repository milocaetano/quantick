//! Durable per-indicator price-hover guide, shared by UI and automation.

use quantick_control::wire::WireU64;
use quantick_control_host::authority::{DURABLE, LAYOUT_PERMISSIONS, SCRIPT_MODULE_ID};

use crate::readback::{EVERY_OPTIONAL_TEST, journal};
use quantick_control::registry::IdempotencyPolicy::Optional;

pub const INDICATOR_GUIDE_EVENT_KIND: &str = "indicator.mouse_vertical_line.changed";

crate::define_capability! {
    pub const INDICATOR_GUIDE_CAPABILITY_ID: &str = "indicator.mouse_vertical_line.set";
    input: struct IndicatorGuideInput {
        pub tab_id: WireU64,
        pub pane_id: WireU64,
        pub slot_id: WireU64,
        pub enabled: bool,
    },
    result: struct IndicatorGuideResult {
        pub tab_id: WireU64,
        pub pane_id: WireU64,
        pub slot_id: WireU64,
        pub enabled: bool,
    },
    spec: INDICATOR_GUIDE = {
        module: SCRIPT_MODULE_ID,
        title: "Set an indicator's mouse vertical line",
        description: "Shows or hides a subtle dashed vertical line in one non-price \
            indicator pane at the x coordinate hovered in its price chart. The choice is \
            stored in the pane's workspace layout.",
        permissions: LAYOUT_PERMISSIONS,
        stale_input_safety: Some(
            "The call names the exact tab, pane and live indicator slot; repeating the \
             same state is harmless and the result reads it back.",
        ),
        posture: DURABLE,
    },
    // How a client reconciles an interrupted call that moves the guide line.
    //
    // `retry_matrix` joins every family's rows into one table; a row belongs
    // here, beside the capability it reconciles.
    readbacks: [journal(
        "indicator.mouse_vertical_line.set",
        Optional,
        INDICATOR_GUIDE_EVENT_KIND,
        "payload.indicator_guide.enabled",
        "an event after the pre-call cursor carries the requested boolean and its payload names the exact tab, pane and slot",
        &[EVERY_OPTIONAL_TEST],
    ).replays_stateful()],
    documents: [],
}
