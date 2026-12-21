//! Descriptor, journaling, refusal, and pane-addressing tests for `chart.settings.set`.
use super::*;
use quantick_control_host::authority::spec_descriptor;
use quantick_stores::candle_settings::ChartSettingsTab;
use serde_json::json;

/// The docked `chart.settings.set` handler.
fn set(
    window: &mut crate::test_support::FakeWindow,
    access: &mut crate::test_support::FakeAccess,
    actor: &quantick_control::envelope::ActorContext,
    input: &Value,
) -> Result<Value, ControlError> {
    crate::call::handler::<ChartSettingsInput, _, _>()(window, access, actor, input)
}

#[test]
fn chart_settings_descriptor_fits_budget_and_is_canonical() {
    let descriptor = spec_descriptor::<
        quantick_control_wire::chart_settings::ChartSettingsInput,
        quantick_control_wire::chart_settings::ChartSettingsResult,
    >(&quantick_control_wire::chart_settings::CHART_SETTINGS);
    let bytes = serde_json::to_vec(&descriptor).unwrap().len();
    assert!(
        bytes <= quantick_control::limits::CONTROL_CAPABILITY_DESCRIPTOR_MAX_BYTES,
        "chart settings descriptor has {bytes} bytes"
    );
    quantick_control::canonical::validate_control_value(&descriptor.input_schema).unwrap();
    quantick_control::canonical::validate_control_value(&descriptor.output_schema).unwrap();
}

/// The call journals what the owner answered and maps its refusals.
#[test]
fn the_call_journals_the_owners_answer_and_types_its_refusals() {
    use crate::test_support::{FakeAccess, FakeWindow};
    let (mut window, actor) = (FakeWindow::new(Vec::new()), FakeWindow::assistant());
    let mut access = FakeAccess::with_budget(0);
    let input = json!({"action": "close"});
    let refused = set(&mut window, &mut access, &actor, &input).unwrap_err();
    assert_eq!(refused.code.as_str(), codes::INVALID_REQUEST);
    window.chart_settings = Err(PresetError::NotWritten("disk full".to_owned()));
    let unwritten = set(&mut window, &mut access, &actor, &input).unwrap_err();
    assert_eq!(unwritten.code.as_str(), codes::CAPABILITY_UNAVAILABLE);
    assert!(unwritten.retryable);
    assert_eq!(
        unwritten.context.details,
        Some(json!({"reason": "presets_not_written"}))
    );
    assert!(access.events.is_empty());
    let result = ChartSettingsResult {
        open: false,
        tab: ChartSettingsTab::default(),
        target: None,
        effective_style: None,
        candle_preset: None,
        built_in_presets: Vec::new(),
        custom_presets: Vec::new(),
        changed: true,
    };
    window.chart_settings = Ok(result.clone());
    let answer = set(&mut window, &mut access, &actor, &input).unwrap();
    assert_eq!(answer, serde_json::to_value(&result).unwrap());
    assert_eq!(access.events[0].kind.as_str(), CHART_SETTINGS_EVENT_KIND);
    assert_eq!(access.events[0].payload, json!({"chart_settings": answer}));
    assert_eq!(window.settings_asked.len(), 3);
}

/// Input the schema refuses never reaches the owner, and journals nothing.
#[test]
fn malformed_input_is_refused_before_the_owner_is_asked() {
    use crate::test_support::{FakeAccess, FakeWindow};
    let (mut window, actor) = (FakeWindow::new(Vec::new()), FakeWindow::assistant());
    let mut access = FakeAccess::with_budget(0);
    for invalid in [
        json!({"action": "open"}),
        json!({"action": "open", "tab": "drawings"}),
    ] {
        let refused = set(&mut window, &mut access, &actor, &invalid).unwrap_err();
        assert_eq!(refused.code.as_str(), codes::INVALID_REQUEST, "{invalid}");
    }
    assert!(window.settings_asked.is_empty());
    assert!(access.events.is_empty());
}

/// A style call's address is refused for its tab before its pane, and only a
/// pane on the resolved tab passes.
#[test]
fn require_pane_refuses_an_unknown_tab_before_an_unknown_pane() {
    use crate::test_support::{FakeTab, FakeWindow};
    let window = FakeWindow::new(vec![FakeTab::new(3, "WIN"), FakeTab::new(8, "WDO")]);
    let held = |index: usize, pane: u64| (index, pane) == (1, 19);
    let rows = [
        ("pane on its tab", 8, 19, None),
        ("unknown tab", 5, 19, Some("no open tab has id 5")),
        (
            "pane not on its tab",
            3,
            19,
            Some("unknown pane on the requested tab"),
        ),
    ];
    for (row, tab, pane, refusal) in rows {
        let answer = require_pane(&window, tab, pane, held);
        match refusal {
            None => assert!(answer.is_ok(), "{row}"),
            Some(words) => {
                let error = answer.unwrap_err();
                assert_eq!(error.code.as_str(), codes::INVALID_REQUEST, "{row}");
                assert!(error.message.contains(words), "{row}: {}", error.message);
            }
        }
    }
}
