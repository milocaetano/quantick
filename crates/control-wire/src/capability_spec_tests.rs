use quantick_control::{registry::IdempotencyPolicy, wire::WireU64};
use quantick_control_host::authority::{DURABLE, LAYOUT_PERMISSIONS};

#[path = "../../control/tests/support/released_pack.rs"]
mod released_pack;
use released_pack::{read_pack, unpack};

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

mod attributed {
    use super::*;

    crate::define_capability! {
        pub const NOTE_ID: &str = "sample.note.set";
        input:
        /// Write the note.
        #[derive(Default)]
        #[schemars(extend("x-sample" = "kept"))]
        struct NoteInput {
            #[serde(default)]
            pub text: String,
        },
        result:
        /// The note as stored.
        #[derive(Eq)]
        struct NoteResult {
            pub text: String,
        },
        spec: NOTE = {
            module: "sample",
            title: "Set the note",
            description: "Writes the note.",
            permissions: LAYOUT_PERMISSIONS,
            stale_input_safety: None,
            posture: DURABLE,
        },
        readbacks: [],
        documents: [("sample-note-input-v1.schema.json", NoteInput)],
    }
}

#[test]
fn struct_attributes_reach_the_type_and_its_schema() {
    assert_eq!(
        (attributed::NOTE.id, attributed::NOTE_ID),
        ("sample.note.set", "sample.note.set")
    );
    assert!(attributed::READBACKS.is_empty());
    let schema = &attributed::documents()[0].1;
    assert_eq!(schema["description"], "Write the note.");
    assert_eq!(schema["x-sample"], "kept");
    assert_eq!(schema["additionalProperties"], serde_json::json!(false));
    let empty: attributed::NoteInput = serde_json::from_value(serde_json::json!({})).unwrap();
    assert_eq!(empty, attributed::NoteInput::default());
    let result = generated_schema_of::<attributed::NoteResult>();
    assert_eq!(result["description"], "The note as stored.");
    fn is_eq<T: Eq>() {}
    is_eq::<attributed::NoteResult>();
}

/// Two wire-only blocks share one module: the second defines no struct and
/// reuses the first's, and neither emits readbacks or documents.
mod family {
    use super::*;

    crate::define_capability! {
        call;
        pub const SHOW_ID: &str = "sample.show";
        input: struct ShowInput { pub tab_id: WireU64 },
        result: struct ShowResult { pub shown: bool },
        spec: SHOW = {
            module: "sample",
            title: "Show",
            description: "Shows the tab.",
            permissions: LAYOUT_PERMISSIONS,
            stale_input_safety: Some("A repeat changes nothing."),
            posture: DURABLE,
        },
    }

    crate::define_capability! {
        call;
        pub const HIDE_ID: &str = "sample.hide";
        spec: HIDE = {
            module: "sample",
            title: "Hide",
            description: "Hides the tab.",
            permissions: LAYOUT_PERMISSIONS,
            stale_input_safety: None,
            posture: DURABLE,
        },
    }

    crate::define_capability! {
        call;
        pub const PEEK_ID: &str = "sample.peek";
        result: struct PeekResult { pub shown: bool },
        spec: PEEK = {
            module: "sample",
            title: "Peek",
            description: "Reads the tab.",
            permissions: LAYOUT_PERMISSIONS,
            stale_input_safety: None,
            posture: DURABLE,
        },
    }
}

#[test]
fn the_wire_only_form_emits_the_id_the_named_structs_and_the_spec() {
    assert_eq!(
        (family::SHOW.id, family::SHOW_ID),
        ("sample.show", "sample.show")
    );
    assert_eq!(
        family::SHOW.stale_input_safety,
        Some("A repeat changes nothing.")
    );
    assert_eq!(
        (family::HIDE.id, family::HIDE.title),
        ("sample.hide", "Hide")
    );
    assert_eq!(family::PEEK.id, "sample.peek");
    assert!(family::PEEK.pagination.is_none());
    let stranger = serde_json::json!({"tab_id": "1", "extra": 1});
    assert!(serde_json::from_value::<family::ShowInput>(stranger).is_err());
    let input = generated_schema_of::<family::ShowInput>();
    assert_eq!(input["additionalProperties"], serde_json::json!(false));
    assert_ne!(
        family::ShowResult { shown: true },
        family::ShowResult { shown: false }
    );
    let result = generated_schema_of::<family::PeekResult>();
    assert_eq!(result.get("additionalProperties"), None);
}

/// A block that emitted no test would leave its types unchecked, so each form
/// is named here: dropping one stops this compiling.
#[test]
fn a_block_emits_the_wire_tests_of_the_structs_it_declares() {
    let _: [fn(); 4] = [
        sample::SAMPLE::input,
        sample::SAMPLE::result,
        family::SHOW::input,
        family::PEEK::result,
    ];
}

fn generated_schema_of<T: schemars::JsonSchema>() -> serde_json::Value {
    quantick_control::schema::generated_schema::<T>()
}

#[test]
fn migrated_capabilities_emit_byte_identical_released_schemas() {
    use quantick_control::schema::generated_schema;

    let released = unpack(&read_pack("v0.1.0"));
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
        (
            "session-pnl-display-set-input-v1.schema.json",
            generated_schema::<crate::pnl_display::SetPnlDisplayInput>(),
        ),
        (
            "session-pnl-display-set-result-v1.schema.json",
            generated_schema::<crate::pnl_display::PnlDisplayResult>(),
        ),
        (
            "tab-workspace-set-input-v1.schema.json",
            generated_schema::<crate::workspace_calls::TabWorkspaceSetInput>(),
        ),
        (
            "tab-workspace-set-result-v1.schema.json",
            generated_schema::<crate::workspace_calls::TabWorkspaceSetResult>(),
        ),
        (
            "workspace-tab-input-v1.schema.json",
            generated_schema::<crate::workspace_calls::WorkspaceTabInput>(),
        ),
        (
            "workspace-save-result-v1.schema.json",
            generated_schema::<crate::workspace_calls::WorkspaceSaveResult>(),
        ),
        (
            "workspace-revert-result-v1.schema.json",
            generated_schema::<crate::workspace_calls::WorkspaceRevertResult>(),
        ),
        (
            "workspace-save-as-input-v1.schema.json",
            generated_schema::<crate::workspace_calls::WorkspaceSaveAsInput>(),
        ),
        (
            "workspace-new-input-v1.schema.json",
            generated_schema::<crate::workspace_calls::WorkspaceNewInput>(),
        ),
        (
            "workspace-new-result-v1.schema.json",
            generated_schema::<crate::workspace_calls::WorkspaceNewResult>(),
        ),
        (
            "workspace-autosave-input-v1.schema.json",
            generated_schema::<crate::workspace_calls::WorkspaceAutosaveInput>(),
        ),
        (
            "workspace-autosave-result-v1.schema.json",
            generated_schema::<crate::workspace_calls::WorkspaceAutosaveResult>(),
        ),
        (
            "workspace-rename-input-v1.schema.json",
            generated_schema::<crate::workspace_calls::WorkspaceRenameInput>(),
        ),
        (
            "workspace-rename-result-v1.schema.json",
            generated_schema::<crate::workspace_calls::WorkspaceRenameResult>(),
        ),
        (
            "workspace-colour-set-input-v1.schema.json",
            generated_schema::<crate::workspace_calls::WorkspaceColourSetInput>(),
        ),
        (
            "workspace-colour-set-result-v1.schema.json",
            generated_schema::<crate::workspace_calls::WorkspaceColourSetResult>(),
        ),
        (
            "workspace-list-input-v1.schema.json",
            generated_schema::<crate::workspace_calls::WorkspaceListInput>(),
        ),
        (
            "workspace-list-result-v1.schema.json",
            generated_schema::<crate::workspace_calls::WorkspaceListResult>(),
        ),
        (
            "tab-close-input-v1.schema.json",
            generated_schema::<crate::workspace_calls::TabCloseInput>(),
        ),
        (
            "tab-close-result-v1.schema.json",
            generated_schema::<crate::workspace_calls::TabCloseResult>(),
        ),
        (
            "workspace-delete-input-v1.schema.json",
            generated_schema::<crate::workspace_calls::WorkspaceDeleteInput>(),
        ),
        (
            "workspace-delete-result-v1.schema.json",
            generated_schema::<crate::workspace_calls::WorkspaceDeleteResult>(),
        ),
        (
            "window-surface-input-v1.schema.json",
            generated_schema::<crate::window_surface::SurfaceInput>(),
        ),
        (
            "window-open-input-v1.schema.json",
            generated_schema::<crate::window_surface::WindowOpenInput>(),
        ),
        (
            "window-indicator-settings-input-v1.schema.json",
            generated_schema::<crate::window_surface::IndicatorSettingsInput>(),
        ),
        (
            "window-toolbox-dock-input-v1.schema.json",
            generated_schema::<crate::window_surface::ToolboxDockInput>(),
        ),
        (
            "window-surface-result-v1.schema.json",
            generated_schema::<crate::window_surface::SurfaceResult>(),
        ),
        (
            "orderflow-settings-open-input-v1.schema.json",
            generated_schema::<crate::orderflow_settings::SettingsOpenInput>(),
        ),
        (
            "orderflow-settings-close-input-v1.schema.json",
            generated_schema::<crate::orderflow_settings::SettingsCloseInput>(),
        ),
        (
            "orderflow-settings-section-set-input-v1.schema.json",
            generated_schema::<crate::orderflow_settings::SettingsSectionInput>(),
        ),
        (
            "orderflow-settings-lights-set-input-v1.schema.json",
            generated_schema::<crate::orderflow_settings::SettingsLightsInput>(),
        ),
        (
            "canvas-window-menu-input-v1.schema.json",
            generated_schema::<crate::canvas::WindowMenuInput>(),
        ),
        (
            "canvas-window-menu-result-v1.schema.json",
            generated_schema::<crate::canvas::WindowMenuResult>(),
        ),
        (
            "canvas-pick-layout-input-v1.schema.json",
            generated_schema::<crate::canvas::PickLayoutInput>(),
        ),
        (
            "canvas-pane-input-v1.schema.json",
            generated_schema::<crate::canvas::PaneInput>(),
        ),
        (
            "canvas-remove-input-v1.schema.json",
            generated_schema::<crate::canvas::RemovePaneInput>(),
        ),
        (
            "canvas-add-widget-input-v1.schema.json",
            generated_schema::<crate::canvas::AddWidgetInput>(),
        ),
        (
            "canvas-float-input-v1.schema.json",
            generated_schema::<crate::canvas::FloatPaneInput>(),
        ),
        (
            "canvas-dock-input-v1.schema.json",
            generated_schema::<crate::canvas::DockPaneInput>(),
        ),
        (
            "canvas-park-input-v1.schema.json",
            generated_schema::<crate::canvas::ParkPaneInput>(),
        ),
        (
            "canvas-pop-out-input-v1.schema.json",
            generated_schema::<crate::canvas::PopOutInput>(),
        ),
        (
            "canvas-resize-input-v1.schema.json",
            generated_schema::<crate::canvas::ResizePaneInput>(),
        ),
        (
            "canvas-result-v1.schema.json",
            generated_schema::<crate::canvas::CanvasResult>(),
        ),
        (
            "indicator-library-editor-result-v1.schema.json",
            generated_schema::<crate::script_editor::EditorResult>(),
        ),
        (
            "indicator-mouse-vertical-line-input-v1.schema.json",
            generated_schema::<crate::indicator_guide::IndicatorGuideInput>(),
        ),
        (
            "indicator-mouse-vertical-line-result-v1.schema.json",
            generated_schema::<crate::indicator_guide::IndicatorGuideResult>(),
        ),
        (
            "indicator-picker-input-v1.schema.json",
            generated_schema::<crate::indicator_picker::PickerInput>(),
        ),
        (
            "indicator-picker-result-v1.schema.json",
            generated_schema::<crate::indicator_picker::PickerResult>(),
        ),
    ];

    for (file, schema) in cases {
        let published = released
            .get(file)
            .unwrap_or_else(|| panic!("missing released schema {file}"));
        let rendered = format!(
            "{}\n",
            serde_json::to_string_pretty(&schema).expect("pretty schema json")
        );
        assert_eq!(&rendered, published, "schema bytes drifted for {file}");
    }
}

/// These grew since v0.1.0, the results by optional fields (the viewport's
/// "Show trades" choice, the order-flow help), the script editor's input by
/// `discard` and the dock tab's by `plugins`: each must stay a compatible version 1 of what the release
/// published, not its bytes.
#[test]
fn grown_schemas_stay_compatible_with_their_release() {
    use quantick_control::schema::{SchemaDirection, generated_schema, require_compatible_version};

    let released = unpack(&read_pack("v0.1.0"));
    let cases = [
        (
            "window-dock-tab-input-v1.schema.json",
            generated_schema::<crate::window_surface::DockTabInput>(),
        ),
        (
            "indicator-library-editor-input-v1.schema.json",
            generated_schema::<crate::script_editor::EditorInput>(),
        ),
        (
            "chart-time-axis-reset-result-v1.schema.json",
            generated_schema::<crate::time_axis::TimeAxisResetResult>(),
        ),
        (
            "chart-price-axis-result-v1.schema.json",
            generated_schema::<crate::price_axis::PriceAxisResult>(),
        ),
        (
            "orderflow-settings-open-result-v1.schema.json",
            generated_schema::<crate::orderflow_settings::SettingsResult>(),
        ),
        (
            "orderflow-settings-close-result-v1.schema.json",
            generated_schema::<crate::orderflow_settings::SettingsResult>(),
        ),
        (
            "orderflow-settings-section-set-result-v1.schema.json",
            generated_schema::<crate::orderflow_settings::SettingsResult>(),
        ),
        (
            "orderflow-settings-lights-set-result-v1.schema.json",
            generated_schema::<crate::orderflow_settings::SettingsResult>(),
        ),
    ];
    for (file, schema) in cases {
        let text = released
            .get(file)
            .unwrap_or_else(|| panic!("missing released schema {file}"));
        let published: serde_json::Value = serde_json::from_str(text).expect("released json");
        let direction = SchemaDirection::of_file_name(file);
        let compatibility = require_compatible_version(direction, 1, &published, 1, &schema)
            .unwrap_or_else(|err| panic!("{file} broke its release: {err:?}"));
        assert!(!compatibility.is_breaking(), "{file}: {compatibility:?}");
    }
}
