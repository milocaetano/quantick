//! The chart context menu's Save drawing preference, independent of workspace Save.
use crate::command::{CommandId, Invoke};
use crate::readback::{EVERY_OPTIONAL_TEST, Expect, journal};
use quantick_control::{registry::IdempotencyPolicy, wire::WireU64};
use quantick_control_host::authority::{DURABLE, LAYOUT_PERMISSIONS};

pub const EVENT_KIND: &str = "chart.drawings.autosave.changed";

crate::define_capability! {
    pub const DRAWING_AUTOSAVE_CAPABILITY_ID: &str = "chart.drawings.autosave.set";
    input: struct Input {
        pub tab_id: WireU64,
        pub pane_id: WireU64,
        /// Omit to inspect. True saves current drawings and resumes autosave;
        /// false suspends drawing writes while retaining the saved snapshot.
        #[serde(default)]
        pub on: Option<bool>,
    },
    result: struct Output {
        pub tab_id: WireU64,
        pub pane_id: WireU64,
        pub on: bool,
        pub changed: bool,
    },
    spec: DRAWING_AUTOSAVE = {
        module: crate::chart::MODULE_ID,
        title: "Set drawing autosave",
        description: "Reads or sets the chart context menu's Save drawing checkbox. Omit on to inspect. On by default, persisted per venue/asset and stable workspace/layout across timeframes. False suspends drawing writes and keeps the saved snapshot; true saves current drawings and resumes autosave. Drawing writes never save pending workspace configuration. Workspace Save and discard never change saved drawings or this preference. Unknown tab or pane and malformed input are refused before changing state. A scope not ready or failed write returns retryable control.capability_unavailable with reason drawing_autosave_not_written; the same explicit value can be retried.",
        permissions: LAYOUT_PERMISSIONS,
        stale_input_safety: Some(
            "The call names the desired value; repeating it is harmless. Omit on to read the effective checkbox state after a lost answer.",
        ),
        posture: DURABLE,
    },
    readbacks: [
        journal(
            DRAWING_AUTOSAVE_CAPABILITY_ID,
            IdempotencyPolicy::Optional,
            EVENT_KIND,
            "payload.drawing_autosave.on",
            "the event for the addressed tab and pane reports the requested value; calling again without on also reads the effective preference",
            &[
                EVERY_OPTIONAL_TEST,
                "drawing_autosave_call_inspects_sets_and_retries",
            ],
        )
        .replays(
            1,
            Expect::Moves,
            r#"{"tab_id": {tab_id}, "pane_id": {pane_id}, "on": false}"#,
        ),
    ],
    documents: [
        ("chart-drawings-autosave-input-v1.schema.json", Input),
        ("chart-drawings-autosave-result-v1.schema.json", Output),
    ],
}

/// `chart.drawings.autosave.set` by name, with the input it decodes.
pub const DRAWING_AUTOSAVE_COMMAND: CommandId<Input> =
    CommandId::new(DRAWING_AUTOSAVE_CAPABILITY_ID);

/// Turn drawing autosave `on` or off for the pane `pane_id` of tab `tab_id`.
#[must_use]
pub fn set((tab_id, pane_id): (u64, u64), on: bool) -> Invoke {
    let input = Input {
        tab_id: WireU64::new(tab_id),
        pane_id: WireU64::new(pane_id),
        on: Some(on),
    };
    Invoke::new(DRAWING_AUTOSAVE_COMMAND, &input)
}
