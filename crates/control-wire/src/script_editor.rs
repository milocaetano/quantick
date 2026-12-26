//! Bounded editor/library control contract; stable ids are separate from titles.
use crate::readback::{EVERY_OPTIONAL_TEST, Expect, journal};
use quantick_control::registry::IdempotencyPolicy;
use quantick_control_host::authority::{
    COCKPIT_LAYOUT_PERMISSION_ID, COCKPIT_PERMISSION_ID, DURABLE,
};
pub use quantick_stores::script_library::{ScriptDocument, ScriptEditorAction};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

pub const EVENT_KIND: &str = "indicator.library.changed";
pub const MAX_PAGE: usize = 64;

#[derive(Clone, Debug, PartialEq, Deserialize, Serialize, JsonSchema)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
pub enum EditorOperation {
    List,
    Inspect,
    Open {
        id: String,
    },
    Copy {
        id: String,
        new_id: String,
    },
    AddToChart {
        id: String,
    },
    SetNumericInput {
        id: String,
        name: String,
        value: NumericValue,
    },
    ReplaceSource {
        source: String,
    },
    Save,
    Discard,
    Close,
}
impl EditorOperation {
    pub fn action(self) -> Option<ScriptEditorAction> {
        Some(match self {
            Self::List | Self::AddToChart { .. } | Self::SetNumericInput { .. } => return None,
            Self::Inspect => ScriptEditorAction::Inspect,
            Self::Open { id } => ScriptEditorAction::Open { id },
            Self::Copy { id, new_id } => ScriptEditorAction::Copy { id, new_id },
            Self::ReplaceSource { source } => ScriptEditorAction::ReplaceSource { source },
            Self::Save => ScriptEditorAction::Save,
            Self::Discard => ScriptEditorAction::Discard,
            Self::Close => ScriptEditorAction::Close,
        })
    }
}
crate::define_capability! {
    pub const SCRIPT_EDITOR_CAPABILITY_ID: &str = "indicator.library.edit";
    input: struct EditorInput {
        pub operation: EditorOperation,
        #[serde(default)]
        pub offset: usize,
        #[serde(default = "default_limit")]
        pub limit: usize,
    },
    result: #[derive(Default)] struct EditorResult {
        pub document: Option<Document>,
        pub dirty: bool,
        pub compiling: bool,
        pub revision: String,
        pub diagnostics: Option<String>,
        pub entries: Vec<LibraryEntry>,
        pub total: usize,
        pub next_offset: Option<usize>,
        /// Committed numeric inputs for the open identity on the focused pane.
        pub numeric_inputs: Vec<NumericInput>,
    },
    spec: SCRIPT_EDITOR = {
        module: "indicator",
        title: "Read, copy and edit indicator source",
        description: "List the script library (1..64 entries per page), open/read source by stable filename id, create a distinct persisted editable copy, replace the open copy's source, save, discard its unsaved edits, add a library identity to the focused chart, set a named numeric input on the open identity attached to the focused pane, inspect editor state or close. Numeric values use explicit int/float types (float values are canonical decimal strings) and must satisfy the current declaration bounds/options. Open/copy validates asynchronously without rewriting source. Close any settings dialog and wait for current source validation and chart declaration publication before a numeric edit; numeric_inputs is empty until ready. Built-in source is read-only. Source is limited to 256 KiB. Edits save and validate after 350 ms idle; valid edits reload existing attached instances, errors retain last-valid chart output. Save writes at once, a source with an error too, and reloads those instances: one the source fails on keeps its last-valid output and is marked stale. Save is refused once when something else changed the file meanwhile. Discard goes back to the file's source. Open, copy and close are refused over unsaved edits. Inspect reports source, revision, dirty/compiling status, diagnostics and up to 64 committed numeric inputs for the open focused attachment. Saved explicit input overrides survive source edits; untouched defaults follow source live and after restart. Copy names use letters, digits, underscores or hyphens followed by .js. Existing names are refused, never overwritten.",
        permissions: &[
            COCKPIT_PERMISSION_ID,
            COCKPIT_LAYOUT_PERMISSION_ID,
            "observe.user_text",
        ],
        stale_input_safety: Some(
            "Open and replace set explicit state. Copy is exclusive: retry with the same idempotency key to recover the original result. Add-to-chart uses the existing library attachment path and is a no-op if that identity is already on the focused pane. Set-numeric-input commits through the existing settings Apply path; repeated explicit values preserve the same durable settings and inspect reconciles them. Inspect/list reconcile current state. Editing never attaches a duplicate chart indicator.",
        ),
        posture: DURABLE,
    },
    readbacks: [journal(
        SCRIPT_EDITOR_CAPABILITY_ID,
        IdempotencyPolicy::Optional,
        EVENT_KIND,
        "payload.script_editor",
        "the event reports the resulting editor revision; inspect reconciles source and diagnostics",
        &[EVERY_OPTIONAL_TEST],
    )
    .replays(
        1,
        Expect::Moves,
        r#"{"operation": {"action": "open", "id": "ema.js"}}"#,
    )],
    documents: [
        ("indicator-library-editor-input-v1.schema.json", EditorInput),
        ("indicator-library-editor-result-v1.schema.json", EditorResult),
    ],
}

fn default_limit() -> usize {
    MAX_PAGE
}

/// `operation` as the script panel invokes it by hand.
#[must_use]
pub fn by_hand(operation: EditorOperation) -> crate::command::Invoke {
    let input = EditorInput {
        operation,
        offset: 0,
        limit: 1,
    };
    let command = crate::command::CommandId::new(SCRIPT_EDITOR_CAPABILITY_ID);
    crate::command::Invoke::new(command, &input)
}
#[derive(Clone, Debug, PartialEq, Default, Deserialize, Serialize, JsonSchema)]
pub struct LibraryEntry {
    pub id: String,
    pub title: String,
    pub read_only: bool,
}
#[derive(Clone, Debug, PartialEq, Default, Deserialize, Serialize, JsonSchema)]
pub struct Document {
    pub id: String,
    pub title: String,
    pub source: String,
    pub read_only: bool,
}
impl From<ScriptDocument> for Document {
    fn from(document: ScriptDocument) -> Self {
        Self {
            id: document.id,
            title: document.title,
            source: document.source,
            read_only: document.read_only,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Deserialize, Serialize, JsonSchema)]
#[serde(
    tag = "type",
    content = "value",
    rename_all = "snake_case",
    deny_unknown_fields
)]
pub enum NumericValue {
    Int(i64),
    Float(quantick_control::wire::CanonicalDecimal),
}

#[derive(Clone, Debug, PartialEq, Deserialize, Serialize, JsonSchema)]
pub struct NumericInput {
    pub name: String,
    pub value: NumericValue,
}

/// Why a script's numeric input edit is refused; `Display` is the wording the call answers with.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum InputError {
    #[error("invalid numeric decimal")]
    InvalidDecimal,
    #[error("numeric input type does not match its declaration")]
    TypeMismatch,
    #[error("numeric input is outside its declared range or options")]
    OutOfRange,
    #[error("unknown script input name")]
    UnknownName,
    #[error("script input name is ambiguous")]
    AmbiguousName,
}

impl From<InputError> for crate::indicator_host::IndicatorRefusal {
    fn from(error: InputError) -> Self {
        Self::Rejected(error.to_string())
    }
}

impl NumericValue {
    /// Validate exactly the numeric spec addressed by its stable input name.
    pub fn validate(
        &self,
        spec: &quantick_indicators::InputSpec,
    ) -> Result<quantick_indicators::InputValue, InputError> {
        use quantick_indicators::{InputSpec, InputValue};
        let input = match self {
            Self::Int(v) => InputValue::Int(*v),
            Self::Float(v) => InputValue::Float(
                v.as_str()
                    .parse::<f64>()
                    .map_err(|_| InputError::InvalidDecimal)?,
            ),
        };
        let valid = match (&input, spec) {
            (
                InputValue::Int(v),
                InputSpec::Int {
                    min, max, options, ..
                },
            ) => {
                min.is_none_or(|lo| *v >= lo)
                    && max.is_none_or(|hi| *v <= hi)
                    && (options.is_empty() || options.contains(v))
            }
            (
                InputValue::Float(v),
                InputSpec::Float {
                    min, max, options, ..
                },
            ) => {
                v.is_finite()
                    && min.is_none_or(|lo| *v >= lo)
                    && max.is_none_or(|hi| *v <= hi)
                    && (options.is_empty() || options.contains(v))
            }
            _ => return Err(InputError::TypeMismatch),
        };
        if !valid {
            return Err(InputError::OutOfRange);
        }
        Ok(input)
    }
    pub fn from_input(value: &quantick_indicators::InputValue) -> Option<Self> {
        match value {
            quantick_indicators::InputValue::Int(v) => Some(Self::Int(*v)),
            quantick_indicators::InputValue::Float(v) => Some(Self::Float(
                quantick_control::wire::CanonicalDecimal::new(if *v == 0.0 {
                    "0".into()
                } else {
                    v.to_string()
                })
                .ok()?,
            )),
            _ => None,
        }
    }
}

pub fn update_numeric_input(
    specs: &[quantick_indicators::InputSpec],
    saved: &[quantick_indicators::InputValue],
    name: &str,
    value: &NumericValue,
) -> Result<Vec<quantick_indicators::InputValue>, InputError> {
    let mut matches = specs
        .iter()
        .enumerate()
        .filter(|(_, spec)| spec.name() == name);
    let (index, _) = matches.next().ok_or(InputError::UnknownName)?;
    if matches.next().is_some() {
        return Err(InputError::AmbiguousName);
    }
    let input = value.validate(&specs[index])?;
    let mut values = quantick_indicators::bind_by_position(
        specs,
        &saved.iter().cloned().map(Some).collect::<Vec<_>>(),
    )
    .values;
    values[index] = input;
    Ok(values)
}

pub fn capture_numeric_inputs(
    specs: &[quantick_indicators::InputSpec],
    saved: &[quantick_indicators::InputValue],
) -> Vec<NumericInput> {
    let values = quantick_indicators::bind_by_position(
        specs,
        &saved.iter().cloned().map(Some).collect::<Vec<_>>(),
    )
    .values;
    specs
        .iter()
        .zip(values)
        .filter_map(|(spec, value)| {
            Some(NumericInput {
                name: spec.name().into(),
                value: NumericValue::from_input(&value)?,
            })
        })
        .take(MAX_PAGE)
        .collect()
}

/// Pure paged projection shared by app and alternate editor hosts.
pub fn capture(
    state: &quantick_stores::script_editor::ScriptEditor,
    entries: &[quantick_stores::script_library::ScriptEntry],
    offset: usize,
    limit: usize,
) -> EditorResult {
    let next = offset.saturating_add(limit);
    EditorResult {
        document: state.document.clone().map(Into::into),
        dirty: state.dirty,
        compiling: state.compiling,
        revision: state.revision.to_string(),
        diagnostics: state.diagnostics.clone(),
        entries: entries
            .iter()
            .skip(offset)
            .take(limit.min(MAX_PAGE))
            .map(|entry| LibraryEntry {
                id: entry.name.clone(),
                title: quantick_stores::script_library::script_title(&entry.name),
                read_only: matches!(
                    entry.origin,
                    quantick_stores::script_library::ScriptOrigin::Embedded(_)
                ),
            })
            .collect(),
        total: entries.len(),
        next_offset: (next < entries.len()).then_some(next),
        numeric_inputs: Vec::new(),
    }
}

#[cfg(test)]
#[path = "script_editor_tests.rs"]
mod numeric_tests;
