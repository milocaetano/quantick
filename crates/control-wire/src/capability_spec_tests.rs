use quantick_control::{registry::IdempotencyPolicy, wire::WireU64};
use quantick_control_host::authority::{DURABLE, LAYOUT_PERMISSIONS};

mod sample {
    use super::*;

    crate::define_capability! {
        pub const SAMPLE_ID: &str = "sample.toggle.set";
        input: struct SampleInput {
            /// Target tab identifier.
            pub tab_id: WireU64,
            pub enabled: bool,
        },
        result: struct SampleResult {
            pub tab_id: WireU64,
            pub enabled: bool,
            pub changed: bool,
        },
        spec: SAMPLE = {
            module: "sample",
            title: "Set sample toggle",
            description: "Switches the sample toggle on one tab.",
            permissions: LAYOUT_PERMISSIONS,
            stale_input_safety: Some("Repeating the value changes nothing."),
            posture: DURABLE,
        },
        readbacks: [
            crate::readback::snapshot(
                SAMPLE_ID,
                IdempotencyPolicy::Optional,
                "sample.state",
                "tabs[].enabled",
                "the tab reports the requested toggle state",
                &[crate::readback::EVERY_OPTIONAL_TEST],
            )
            .replays_stateful(),
        ],
        documents: [
            ("sample-toggle-input-v1.schema.json", SampleInput),
            ("sample-toggle-result-v1.schema.json", SampleResult),
        ],
    }
}

#[test]
fn define_capability_generates_wire_types_spec_readbacks_and_schemas() {
    assert_eq!(sample::SAMPLE_ID, "sample.toggle.set");
    assert_eq!(sample::SAMPLE.id, "sample.toggle.set");
    assert_eq!(sample::SAMPLE.module, "sample");
    assert_eq!(sample::READBACKS.len(), 1);
    assert_eq!(sample::READBACKS[0].capability, "sample.toggle.set");

    let docs = sample::documents();
    assert_eq!(docs.len(), 2);
    assert_eq!(docs[0].0, "sample-toggle-input-v1.schema.json");
    assert_eq!(docs[1].0, "sample-toggle-result-v1.schema.json");
    assert_eq!(docs[0].1["additionalProperties"], serde_json::json!(false));

    // Unknown fields on input are rejected via #[serde(deny_unknown_fields)].
    let unknown = serde_json::json!({"tab_id": "1", "enabled": true, "extra": 1});
    assert!(serde_json::from_value::<sample::SampleInput>(unknown).is_err());

    let valid = serde_json::json!({"tab_id": "1", "enabled": true});
    let parsed: sample::SampleInput = serde_json::from_value(valid).expect("valid input");
    assert_eq!(parsed.tab_id, WireU64::new(1));
    assert!(parsed.enabled);
}

#[test]
fn migrated_capabilities_emit_byte_identical_released_schemas() {
    use quantick_control::schema::generated_schema;
    use std::path::Path;

    let released =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../schemas/control/released/v0.1.0");
    let cases = [
        (
            "orderflow-bubble-scale-input-v1.schema.json",
            generated_schema::<crate::bubble_scale::BubbleScaleInput>(),
        ),
        (
            "orderflow-bubble-scale-result-v1.schema.json",
            generated_schema::<crate::bubble_scale::BubbleScaleResult>(),
        ),
        (
            "appearance-apply-input-v1.schema.json",
            generated_schema::<crate::appearance::ApplyInput>(),
        ),
        (
            "appearance-apply-result-v1.schema.json",
            generated_schema::<crate::appearance::ApplyResult>(),
        ),
        (
            "observer-appearance-state-v1.schema.json",
            generated_schema::<crate::appearance::AppearanceSnapshot>(),
        ),
        (
            "chart-tape-view-input-v1.schema.json",
            generated_schema::<crate::tape_view::TapeViewInput>(),
        ),
        (
            "chart-tape-view-result-v1.schema.json",
            generated_schema::<crate::tape_view::TapeViewResult>(),
        ),
        (
            "chart-time-axis-reset-input-v1.schema.json",
            generated_schema::<crate::time_axis::TimeAxisResetInput>(),
        ),
        (
            "chart-time-axis-reset-result-v1.schema.json",
            generated_schema::<crate::time_axis::TimeAxisResetResult>(),
        ),
        (
            "orderflow-tape-fold-set-input-v1.schema.json",
            generated_schema::<crate::tape_fold::TapeFoldInput>(),
        ),
        (
            "orderflow-tape-fold-set-result-v1.schema.json",
            generated_schema::<crate::tape_fold::TapeFoldResult>(),
        ),
        (
            "orderflow-tape-market-fold-set-input-v1.schema.json",
            generated_schema::<crate::tape_market_fold::TapeMarketFoldInput>(),
        ),
        (
            "orderflow-tape-market-fold-set-result-v1.schema.json",
            generated_schema::<crate::tape_market_fold::TapeMarketFoldResult>(),
        ),
        (
            "orderflow-tape-view-set-input-v1.schema.json",
            generated_schema::<crate::tape_view_set::TapeViewSetInput>(),
        ),
        (
            "orderflow-tape-view-set-result-v1.schema.json",
            generated_schema::<crate::tape_view_set::TapeViewSetResult>(),
        ),
        (
            "orderflow-tick-bubbles-input-v1.schema.json",
            generated_schema::<crate::tick_bubbles::TickBubblesInput>(),
        ),
        (
            "orderflow-tick-bubbles-result-v1.schema.json",
            generated_schema::<crate::tick_bubbles::TickBubblesResult>(),
        ),
        (
            "chart-price-axis-input-v1.schema.json",
            generated_schema::<crate::price_axis::PriceAxisInput>(),
        ),
        (
            "chart-price-axis-result-v1.schema.json",
            generated_schema::<crate::price_axis::PriceAxisResult>(),
        ),
        (
            "chart-price-tag-progress-input-v1.schema.json",
            generated_schema::<crate::price_tag_progress::PriceTagProgressInput>(),
        ),
        (
            "chart-price-tag-progress-result-v1.schema.json",
            generated_schema::<crate::price_tag_progress::PriceTagProgressResult>(),
        ),
        (
            "alerts-script-history-input-v1.schema.json",
            generated_schema::<crate::script_alarms::Input>(),
        ),
        (
            "alerts-script-history-result-v1.schema.json",
            generated_schema::<crate::script_alarms::History>(),
        ),
        (
            "alerts-script-fired-event-v1.schema.json",
            generated_schema::<crate::script_alarms::ScriptAlarm>(),
        ),
    ];

    for (file, schema) in cases {
        let on_disk = std::fs::read_to_string(released.join(file))
            .unwrap_or_else(|err| panic!("failed to read released schema {file}: {err}"))
            .replace("\r\n", "\n");
        let rendered = format!(
            "{}\n",
            serde_json::to_string_pretty(&schema).expect("pretty schema json")
        );
        assert_eq!(rendered, on_disk, "schema bytes drifted for {file}");
    }
}
