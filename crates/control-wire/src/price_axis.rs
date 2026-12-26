//! Explicit per-pane price framing, shared by the chart and independent tape,
//! and whether a pane's price axis is open or closed to a ruler strip.

use quantick_control::{
    error::ControlError,
    registry::IdempotencyPolicy,
    wire::{CanonicalDecimal, WireU64},
};
use quantick_control_host::authority::{DURABLE, LAYOUT_PERMISSIONS, TRANSIENT};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::chart::{MODULE_ID, SCOPE_ID, ViewportSnapshot};
use crate::command::CommandId;
use crate::readback::{EVERY_OPTIONAL_TEST, Expect, snapshot};

crate::define_capability! {
    pub const PRICE_AXIS_CAPABILITY_ID: &str = "chart.price_axis.set";
    input: struct PriceAxisInput {
        pub tab_id: WireU64,
        pub pane_id: WireU64,
        pub mode: PriceAxisMode,
    },
    result: struct PriceAxisResult {
        pub tab_id: WireU64,
        pub pane_id: WireU64,
        pub viewport: ViewportSnapshot,
    },
    spec: PRICE_AXIS = {
        module: MODULE_ID,
        title: "Set a pane's price axis",
        description: "Sets an explicit manual price range or resumes the pane's own automatic fit. While the pane shows live, a range that holds the last price keeps its span and slides to keep that price on screen; one that leaves it out holds still until a return to live (`viewport.price_follows_live`). Applies to the chart or independent tape without changing its time window or other panes.",
        permissions: LAYOUT_PERMISSIONS,
        stale_input_safety: Some(
            "Stable tab and pane IDs select one price axis; setting the same range or automatic mode is harmless, and the result reports the actual framing.",
        ),
        posture: TRANSIENT,
    },
    readbacks: [
        snapshot(
            PRICE_AXIS_CAPABILITY_ID,
            IdempotencyPolicy::Optional,
            SCOPE_ID,
            "panes[].viewport",
            "The target pane reports manual framing with the requested price_range, or automatic fitting after reset.",
            &[
                EVERY_OPTIONAL_TEST,
                "the_price_axis_call_holds_manual_tape_framing_and_reads_it_back_without_moving_the_left_pane",
            ],
        )
        .replays(
            1,
            Expect::Moves,
            r#"{"tab_id": {tab_id}, "pane_id": {pane_id}, "mode": {"kind": "manual", "low": "80", "high": "120"}}"#,
        ),
        snapshot(
            PRICE_AXIS_OPEN_CAPABILITY_ID,
            IdempotencyPolicy::Optional,
            SCOPE_ID,
            "panes[].viewport.price_axis_open",
            "the addressed pane reports the requested price_axis_open; every other pane keeps its own",
            &[
                EVERY_OPTIONAL_TEST,
                "the_open_call_moves_the_addressed_axis_alone_and_answers_what_stands",
            ],
        )
        .replays(
            1,
            Expect::Moves,
            r#"{"tab_id": {tab_id}, "pane_id": {pane_id}, "open": false}"#,
        ),
        // After the row above, which left one axis closed for this one to open.
        snapshot(
            PRICE_AXIS_OPEN_ALL_CAPABILITY_ID,
            IdempotencyPolicy::Optional,
            SCOPE_ID,
            "panes[].viewport.price_axis_open",
            "every pane of every open tab reports the requested price_axis_open",
            &[
                EVERY_OPTIONAL_TEST,
                "the_open_all_call_moves_every_axis_that_stands_otherwise",
            ],
        )
        .replays(1, Expect::Moves, r#"{"open": true}"#),
    ],
    documents: [
        ("chart-price-axis-input-v1.schema.json", PriceAxisInput),
        ("chart-price-axis-result-v1.schema.json", PriceAxisResult),
        ("chart-price-axis-open-input-v1.schema.json", PriceAxisOpenInput),
        ("chart-price-axis-open-result-v1.schema.json", PriceAxisOpenResult),
        ("chart-price-axis-open-all-input-v1.schema.json", PriceAxisOpenAllInput),
        ("chart-price-axis-open-all-result-v1.schema.json", PriceAxisOpenAllResult),
    ],
}

// Do not copy this call for a new per-pane on/off setting: add a row to
// `PANE_SETTINGS`, and to `SETTABLE_SETTINGS` so agents can set it, in
// `crates/stores/src/pane_setting.rs`. `chart.pane_menu.invoke` sets it with
// `set_pane_switch`; `chart.summary` reports it in `panes[].settings`.
crate::define_capability! {
    call;
    pub const PRICE_AXIS_OPEN_CAPABILITY_ID: &str = "chart.price_axis.open.set";
    input: struct PriceAxisOpenInput {
        /// The tab, as `chart.summary` lists it.
        pub tab_id: WireU64,
        /// A pane on that tab, as `chart.summary` lists it: the choice is that
        /// pane's alone, its indicator panes included.
        pub pane_id: WireU64,
        /// `true` opens the axis at its fitted width; `false` closes it to a
        /// thin ruler strip.
        pub open: bool,
    },
    result: struct PriceAxisOpenResult {
        pub tab_id: WireU64,
        pub pane_id: WireU64,
        /// The pane's axis as it stands after the call.
        pub open: bool,
        /// Whether the call moved it; `false` when it already stood there.
        pub changed: bool,
    },
    spec: PRICE_AXIS_OPEN = {
        module: MODULE_ID,
        title: "Open or close a pane's price axis",
        description: "Opens one pane's price axis, or closes it to a thin ruler strip: the chart takes the freed width, the price tags stand inside it and the grid's prices show only while the pointer or the keyboard focus is on the pane. The price range does not change. A workspace edit: the tab's workspace keeps it for that pane. The price axis menu's Price axis row makes the same change. Open by default.",
        permissions: LAYOUT_PERMISSIONS,
        stale_input_safety: Some(
            "Stable tab and pane IDs name one pane before anything changes; setting the value it already has changes nothing, and chart.summary reports it as viewport.price_axis_open.",
        ),
        posture: DURABLE,
    },
}

crate::define_capability! {
    call;
    pub const PRICE_AXIS_OPEN_ALL_CAPABILITY_ID: &str = "chart.price_axis.open.set_all";
    input: struct PriceAxisOpenAllInput {
        /// `true` opens every pane's price axis; `false` closes them.
        pub open: bool,
    },
    result: struct PriceAxisOpenAllResult {
        /// Every pane's axis as it stands after the call.
        pub open: bool,
        /// The panes of the open tabs, all standing at `open`.
        pub panes: WireU64,
        /// How many of them the call moved.
        pub changed: WireU64,
    },
    spec: PRICE_AXIS_OPEN_ALL = {
        module: MODULE_ID,
        title: "Open or close every pane's price axis",
        description: "Opens or closes the price axis of every pane of every open tab, as chart.price_axis.open.set does for one. A workspace edit on each tab it moves; a pane opened later opens as its own workspace says.",
        permissions: LAYOUT_PERMISSIONS,
        stale_input_safety: Some(
            "The call names the state every axis ends in, so a repeat changes nothing; chart.summary reports each as viewport.price_axis_open.",
        ),
        posture: DURABLE,
    },
}

/// `chart.price_axis.set` by name, with the input it decodes.
pub const PRICE_AXIS_COMMAND: CommandId<PriceAxisInput> = CommandId::new(PRICE_AXIS_CAPABILITY_ID);

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum PriceAxisMode {
    /// Resume the pane's own automatic price fit.
    Auto,
    /// Hold this range until the operator changes or resets it.
    Manual {
        low: CanonicalDecimal,
        high: CanonicalDecimal,
    },
}

impl PriceAxisMode {
    pub fn range(&self) -> Result<Option<(f64, f64)>, ControlError> {
        let Self::Manual { low, high } = self else {
            return Ok(None);
        };
        let invalid = || {
            ControlError::invalid_request("manual price bounds must be finite with low below high")
        };
        let low = low.as_str().parse::<f64>().map_err(|_| invalid())?;
        let high = high.as_str().parse::<f64>().map_err(|_| invalid())?;
        if !low.is_finite() || !high.is_finite() || low >= high || !(high - low).is_finite() {
            return Err(invalid());
        }
        Ok(Some((low, high)))
    }
}
