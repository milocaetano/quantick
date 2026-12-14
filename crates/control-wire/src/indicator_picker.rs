//! Bounded, retry-safe control of the indicator library dialog.
use crate::readback::{EVERY_OPTIONAL_TEST, Expect, Readback, journal};
use quantick_control::{registry::IdempotencyPolicy, wire::WireU64};
use quantick_control_host::authority::{
    COCKPIT_LAYOUT_PERMISSION_ID, COCKPIT_PERMISSION_ID, Spec, TRANSIENT,
};
use quantick_stores::indicator_picker::{Category, Choice, Entry, Picker, Request};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

pub const PICKER_CAPABILITY_ID: &str = "indicator.picker.set";
pub const EVENT_KIND: &str = "indicator.picker.changed";
pub const MAX_QUERY_BYTES: usize = 256;
pub const MAX_PAGE: usize = 64;

#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
pub enum PickerAction {
    Inspect,
    Open,
    Close,
    Search { query: String, category: String },
}
#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct PickerInput {
    pub operation: PickerAction,
    #[serde(default)]
    pub offset: usize,
    #[serde(default = "default_limit")]
    pub limit: usize,
}
fn default_limit() -> usize {
    MAX_PAGE
}
#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
pub struct PickerEntry {
    pub id: String,
    pub name: String,
    pub category: String,
}
#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
pub struct PickerResult {
    pub open: bool,
    pub tab_id: Option<WireU64>,
    pub pane_id: Option<WireU64>,
    pub query: String,
    pub category: String,
    pub categories: Vec<String>,
    pub entries: Vec<PickerEntry>,
    pub total: usize,
    pub next_offset: Option<usize>,
}

/// Why a picker request is refused.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum RequestError {
    Limit,
    Query,
    Category,
}

impl std::fmt::Display for RequestError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Limit => "limit must be in 1..=64",
            Self::Query => "query exceeds 256 bytes",
            Self::Category => "unknown indicator category",
        })
    }
}

impl std::error::Error for RequestError {}

/// Validate the whole request into the owner's transition; a refused request
/// never reaches the picker, so not even a focus change is reconciled.
///
/// # Errors
///
/// A page limit outside 1..=64, a query over 256 bytes or an unknown category.
pub fn request(input: &PickerInput) -> Result<Request, RequestError> {
    if input.limit == 0 || input.limit > MAX_PAGE {
        return Err(RequestError::Limit);
    }
    Ok(match &input.operation {
        PickerAction::Inspect => Request::Inspect,
        PickerAction::Open => Request::Open,
        PickerAction::Close => Request::Close,
        PickerAction::Search { query, category } => {
            if query.len() > MAX_QUERY_BYTES {
                return Err(RequestError::Query);
            }
            Request::Search {
                query: query.clone(),
                category: Category::parse(category).ok_or(RequestError::Category)?,
            }
        }
    })
}
/// One page of the owner's sitting and the entries matching it.
#[must_use]
pub fn result(picker: &Picker, entries: Vec<Entry>, input: &PickerInput) -> PickerResult {
    let total = entries.len();
    let next = input.offset.saturating_add(input.limit);
    PickerResult {
        open: picker.target.is_some(),
        tab_id: picker.target.map(|t| WireU64::new(t.0)),
        pane_id: picker.target.map(|t| WireU64::new(t.1)),
        query: picker.query.clone(),
        category: picker.category.id().into(),
        categories: Category::ALL.iter().map(|c| c.id().into()).collect(),
        entries: entries
            .into_iter()
            .skip(input.offset)
            .take(input.limit)
            .map(|e| PickerEntry {
                id: match e.choice {
                    Choice::Native(id) => id.into(),
                    Choice::Script(index) => format!("script.{index}"),
                },
                name: e.name.chars().take(512).collect(),
                category: e.category.id().into(),
            })
            .collect(),
        total,
        next_offset: (next < total).then_some(next),
    }
}
pub const PICKER: Spec = Spec {
    id: PICKER_CAPABILITY_ID,
    module: "indicator",
    title: "Inspect and search the indicator picker",
    description: "Opens or closes the centered indicator picker on the focused pane, searches its built-in and script library by case-insensitive name, or inspects its current state. Search does not attach an indicator. Categories: all, native, scripts, active. Active slots and their errors are read through analysis.indicators. Results are paginated (1..64); script IDs are library indices for this process. Changing focus dismisses the sitting. All operations return the state and matching library entries.",
    permissions: &[
        COCKPIT_PERMISSION_ID,
        COCKPIT_LAYOUT_PERMISSION_ID,
        "observe.user_text",
    ],
    stale_input_safety: Some(
        "Open, close and search set explicit state and are safe to repeat. Inspect returns state without opening the dialog. No indicator is attached or removed.",
    ),
    posture: TRANSIENT,
    pagination: None,
};
pub const READBACKS: &[Readback] = &[journal(
    PICKER_CAPABILITY_ID,
    IdempotencyPolicy::Optional,
    EVENT_KIND,
    "payload.indicator_picker",
    "the event reports the picker state after the call",
    &[EVERY_OPTIONAL_TEST],
)
.replays(1, Expect::Moves, r#"{"operation": {"action": "open"}}"#)];

/// Published schemas of the indicator picker.
pub fn documents() -> Vec<(&'static str, serde_json::Value)> {
    use quantick_control::schema::generated_schema as schema;
    vec![
        (
            "indicator-picker-input-v1.schema.json",
            schema::<PickerInput>(),
        ),
        (
            "indicator-picker-result-v1.schema.json",
            schema::<PickerResult>(),
        ),
    ]
}

#[cfg(test)]
#[path = "indicator_picker_tests.rs"]
mod indicator_picker_tests;
