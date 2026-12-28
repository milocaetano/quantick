//! Native indicator operations over the same layout entries as the settings UI.
mod decimal;
use crate::command::{CommandId, Invoke};
use quantick_control::{registry::IdempotencyPolicy, wire::WireU64};
use quantick_control_host::authority::{
    COCKPIT_INDICATORS_PERMISSION_ID, COCKPIT_PERMISSION_ID, DURABLE, INDICATORS_CHANGED_RISK_FLAG,
    INDICATORS_EFFECT_ID, Posture, READ, Spec,
};
use quantick_indicators::{InputSpec, InputValue, Rgba8, SourceId};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fmt::Display;

pub const EDIT_CAPABILITY_ID: &str = "indicator.native.edit";
pub const LIST_CAPABILITY_ID: &str = "indicator.native.list";
pub const EVENT: &str = "indicator.native.changed";
pub const SLOT_SET_CAPABILITY_ID: &str = "indicator.slot.set";
pub const SLOT_EVENT: &str = "indicator.slot.changed";
pub const MAX_PAGE: usize = 64;

/// Why a native indicator request is refused; `Display` is the wording the call answers with.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum WireError {
    #[error("unknown source")]
    UnknownSource,
    /// `takes` is [`accepted`].
    #[error("invalid type or value for input {name}; it takes {takes}")]
    InvalidInput { name: String, takes: String },
    #[error("plot width must be in 0.5..=8")]
    PlotWidth,
    #[error("unknown native indicator")]
    UnknownNative,
    #[error("unknown native input name")]
    UnknownInputName,
    #[error("limit must be in 1..=64")]
    PageLimit,
    #[error("close indicator settings before control edits")]
    SettingsOpen,
    #[error("unknown native slot")]
    UnknownSlot,
    #[error("unknown plot index")]
    UnknownPlot,
    #[error("wait for indicator to load")]
    NotLoaded,
    #[error(
        "not a saved indicator slot; operator-attached overlays are removed with indicator.script.detach"
    )]
    NotSavedSlot,
}

impl From<WireError> for crate::indicator_host::IndicatorRefusal {
    fn from(error: WireError) -> Self {
        Self::Rejected(error.to_string())
    }
}
#[derive(Clone, Debug, Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Target {
    pub tab_id: WireU64,
    pub pane_id: WireU64,
}
#[derive(Clone, Debug, PartialEq, Deserialize, Serialize, JsonSchema)]
#[serde(
    tag = "type",
    content = "value",
    rename_all = "snake_case",
    deny_unknown_fields
)]
pub enum Value {
    Int(i64),
    Float(
        #[serde(with = "decimal::float")]
        #[schemars(with = "quantick_control::wire::CanonicalDecimal")]
        f64,
    ),
    Bool(bool),
    Color([u8; 4]),
    Str(String),
    Source(String),
}
impl Value {
    pub fn from_input(value: &InputValue) -> Self {
        match value {
            InputValue::Int(v) => Self::Int(*v),
            InputValue::Float(v) => Self::Float(*v),
            InputValue::Bool(v) => Self::Bool(*v),
            InputValue::Color(v) => Self::Color([v.r, v.g, v.b, v.a]),
            InputValue::Str(v) => Self::Str(v.clone()),
            InputValue::Source(v) => Self::Source(v.as_str().into()),
        }
    }
    pub fn validate(&self, spec: &InputSpec) -> Result<InputValue, WireError> {
        let value = match (self, spec) {
            (
                Self::Int(v),
                InputSpec::Int {
                    min, max, options, ..
                },
            ) if min.is_none_or(|m| *v >= m)
                && max.is_none_or(|m| *v <= m)
                && (options.is_empty() || options.contains(v)) =>
            {
                InputValue::Int(*v)
            }
            (
                Self::Float(v),
                InputSpec::Float {
                    min, max, options, ..
                },
            ) if v.is_finite()
                && min.is_none_or(|m| *v >= m)
                && max.is_none_or(|m| *v <= m)
                && (options.is_empty() || options.contains(v)) =>
            {
                InputValue::Float(*v)
            }
            (Self::Bool(v), InputSpec::Bool { .. }) => InputValue::Bool(*v),
            (Self::Color(v), InputSpec::Color { .. }) => {
                InputValue::Color(Rgba8::new(v[0], v[1], v[2], v[3]))
            }
            (Self::Str(v), InputSpec::Str { options, .. })
                if v.len() <= 256 && (options.is_empty() || options.contains(v)) =>
            {
                InputValue::Str(v.clone())
            }
            (Self::Str(v), InputSpec::Time { .. })
                if spec.takes_type_of(&InputValue::Str(v.clone())) =>
            {
                InputValue::Str(v.clone())
            }
            (Self::Source(v), InputSpec::Source { .. }) => InputValue::Source(
                SourceId::ALL
                    .into_iter()
                    .find(|s| s.as_str() == v)
                    .ok_or(WireError::UnknownSource)?,
            ),
            _ => {
                return Err(WireError::InvalidInput {
                    name: spec.name().to_owned(),
                    takes: accepted(spec),
                });
            }
        };
        Ok(value)
    }
}

/// The values `spec` takes and its default, as a call writes it:
/// `a whole number from 1 to 10; {"type":"int","value":3} by default`.
#[must_use]
pub fn accepted(spec: &InputSpec) -> String {
    fn number<T: Display>(what: &str, min: Option<T>, max: Option<T>, one_of: &[T]) -> String {
        match (one_of, min, max) {
            ([], None, None) => what.to_owned(),
            ([], Some(min), None) => format!("{what} of {min} or more"),
            ([], None, Some(max)) => format!("{what} of {max} or less"),
            ([], Some(min), Some(max)) => format!("{what} from {min} to {max}"),
            _ => listed(one_of),
        }
    }
    fn listed<T: Display>(one_of: &[T]) -> String {
        let words: Vec<_> = one_of.iter().map(T::to_string).collect();
        format!("one of {}", words.join(", "))
    }
    let what = match spec {
        InputSpec::Int {
            min, max, options, ..
        } => number("a whole number", *min, *max, options),
        InputSpec::Float {
            min, max, options, ..
        } => number("a number", *min, *max, options),
        InputSpec::Bool { .. } => "true or false".to_owned(),
        InputSpec::Color { .. } => "red, green, blue and opacity, each 0 to 255".to_owned(),
        InputSpec::Str { options, .. } if options.is_empty() => {
            "a text of at most 256 bytes".to_owned()
        }
        InputSpec::Str { options, .. } => listed(options),
        InputSpec::Time { .. } => "a time of day from 00:00 to 23:59, such as 09:30".to_owned(),
        InputSpec::Source { .. } => listed(&SourceId::ALL.map(|source| source.as_str())),
    };
    let default = serde_json::to_string(&Value::from_input(&spec.default_value()));
    default.map_or(what.clone(), |default| {
        format!("{what}; {default} by default")
    })
}

#[derive(Clone, Debug, Default, Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct PlotStyle {
    pub visible: Option<bool>,
    pub color: Option<[u8; 4]>,
    #[serde(default, with = "decimal::width")]
    #[schemars(with = "Option<quantick_control::wire::CanonicalDecimal>")]
    pub width: Option<f32>,
}
impl PlotStyle {
    pub fn validate(&self) -> Result<(), WireError> {
        if self
            .width
            .is_some_and(|w| !w.is_finite() || !(0.5..=8.0).contains(&w))
        {
            return Err(WireError::PlotWidth);
        }
        Ok(())
    }
}
#[derive(Clone, Debug, Deserialize, Serialize, JsonSchema)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
pub enum Operation {
    Add {
        native_id: String,
    },
    SetInputs {
        slot_id: WireU64,
        values: BTreeMap<String, Value>,
    },
    SetPlotStyle {
        slot_id: WireU64,
        plot: usize,
        style: PlotStyle,
    },
    SetHidden {
        slot_id: WireU64,
        hidden: bool,
    },
    Remove {
        slot_id: WireU64,
    },
}
impl Operation {
    pub fn slot(&self) -> Option<u64> {
        match self {
            Self::Add { .. } => None,
            Self::SetInputs { slot_id, .. }
            | Self::SetPlotStyle { slot_id, .. }
            | Self::SetHidden { slot_id, .. }
            | Self::Remove { slot_id } => Some(slot_id.get()),
        }
    }
}
#[derive(Clone, Debug, Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct EditInput {
    pub target: Target,
    pub operation: Operation,
}
/// What `indicator.slot.set` does to a saved slot of any kind, native or script.
#[derive(Clone, Copy, Debug, Deserialize, Serialize, JsonSchema)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
pub enum SlotOp {
    SetHidden {
        hidden: bool,
    },
    /// A struct variant so a stray field, such as native edit's `slot_id`,
    /// is refused rather than ignored.
    Remove {},
}
#[derive(Clone, Debug, Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SlotSetInput {
    pub target: Target,
    pub slot_id: WireU64,
    pub op: SlotOp,
}
#[derive(Clone, Debug, Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ListInput {
    pub target: Target,
    #[serde(default)]
    pub offset: usize,
    #[serde(default = "page_size")]
    pub limit: usize,
}
fn page_size() -> usize {
    MAX_PAGE
}
#[derive(Clone, Debug, Deserialize, Serialize, JsonSchema)]
pub struct Entry {
    pub slot_id: WireU64,
    pub native_id: String,
    pub hidden: bool,
    pub inputs: BTreeMap<String, Value>,
    pub plot_styles: Vec<PlotStyle>,
    pub loaded: bool,
}
#[derive(Clone, Debug, Deserialize, Serialize, JsonSchema)]
pub struct CatalogEntry {
    pub native_id: String,
    pub title: String,
    pub source_note: Option<String>,
    pub defaults: BTreeMap<String, Value>,
    pub plot_count: usize,
}
#[derive(Clone, Debug, Deserialize, Serialize, JsonSchema)]
pub struct ListResult {
    pub target: Target,
    pub catalog: Vec<CatalogEntry>,
    pub entries: Vec<Entry>,
    pub total: usize,
    pub next_offset: Option<usize>,
}
#[derive(Clone, Debug, Deserialize, Serialize, JsonSchema)]
pub struct EditResult {
    pub target: Target,
    pub slot_id: WireU64,
    pub removed: bool,
}
/// The native edit, as the toolbar's add invokes it.
pub const EDIT_COMMAND: CommandId<EditInput> = CommandId::new(EDIT_CAPABILITY_ID);
/// The slot set, as the toolbar's hide, show and remove invoke it.
pub const SLOT_SET_COMMAND: CommandId<SlotSetInput> = CommandId::new(SLOT_SET_CAPABILITY_ID);
fn target(tab_id: u64, pane_id: u64) -> Target {
    Target {
        tab_id: WireU64::new(tab_id),
        pane_id: WireU64::new(pane_id),
    }
}
/// Add native `native_id` to the pane `pane_id` of tab `tab_id`.
#[must_use]
pub fn add(tab_id: u64, pane_id: u64, native_id: &str) -> Invoke {
    let operation = Operation::Add {
        native_id: native_id.to_owned(),
    };
    let target = target(tab_id, pane_id);
    Invoke::new(EDIT_COMMAND, &EditInput { target, operation })
}
/// Run `op` on saved slot `slot` of the pane `pane_id` of tab `tab_id`.
#[must_use]
pub fn set_slot(tab_id: u64, pane_id: u64, slot: u64, op: SlotOp) -> Invoke {
    let input = SlotSetInput {
        target: target(tab_id, pane_id),
        slot_id: WireU64::new(slot),
        op,
    };
    Invoke::new(SLOT_SET_COMMAND, &input)
}
/// Validate a whole patch before sending any worker command or persistence edit.
pub fn inputs(
    native_id: &str,
    saved: &[InputValue],
    patch: &BTreeMap<String, Value>,
) -> Result<Vec<InputValue>, WireError> {
    let specs = quantick_indicators::native::native(native_id)
        .ok_or(WireError::UnknownNative)?
        .default_inputs();
    if patch
        .keys()
        .any(|key| !specs.iter().any(|s| s.name() == key))
    {
        return Err(WireError::UnknownInputName);
    }
    specs
        .iter()
        .enumerate()
        .map(|(i, s)| match patch.get(s.name()) {
            Some(v) => v.validate(s),
            None => Ok(saved.get(i).cloned().unwrap_or_else(|| s.default_value())),
        })
        .collect()
}
pub fn catalog() -> Vec<CatalogEntry> {
    quantick_indicators::native::NATIVES
        .iter()
        .map(|n| {
            let instance = n.build();
            let d = instance.descriptor();
            CatalogEntry {
                native_id: n.id.into(),
                title: n.menu_label.into(),
                source_note: n.source_note().map(str::to_owned),
                defaults: d
                    .inputs
                    .iter()
                    .map(|s| (s.name().into(), Value::from_input(&s.default_value())))
                    .collect(),
                plot_count: d.plots.len(),
            }
        })
        .collect()
}
/// Editing native indicators: no undo restores overwritten settings or
/// removed user-owned entries, so the call is keyed and not reversible. As
/// for recovery, `destructive: true` would demand a revision guard this host
/// does not support.
const INDICATORS: Posture = Posture {
    effect: INDICATORS_EFFECT_ID,
    risk_flags: &[INDICATORS_CHANGED_RISK_FLAG],
    reversible: false,
    idempotency: IdempotencyPolicy::Required,
    cost: 4096,
    ..DURABLE
};

pub const EDIT: Spec = Spec {
    id: EDIT_CAPABILITY_ID,
    module: "indicator",
    title: "Edit a native indicator",
    description: "Add, configure inputs or plot style, hide or remove native indicators on an exact tab and pane. Add creates a new instance. Slot IDs come from indicator.native.list. Input patches use declared names and typed values. Float values and plot widths use canonical decimal strings (for example \"2.5\"). Plot style replaces one plot override; null fields restore defaults, color is RGBA (alpha is opacity). Requires explicit cockpit.indicators consent, including changes to user-created indicators; removal and overwritten settings have no undo. Uses the same layout persistence and mirroring as UI edits. Close settings before control edits. Read committed settings with indicator.native.list.",
    permissions: &[COCKPIT_PERMISSION_ID, COCKPIT_INDICATORS_PERMISSION_ID],
    stale_input_safety: Some(
        "Exact pane and slot identities are validated. A required idempotency key replays the original answer within the connection; a different key permits another instance.",
    ),
    posture: INDICATORS,
    pagination: None,
};
pub const SLOT_SET: Spec = Spec {
    id: SLOT_SET_CAPABILITY_ID,
    module: "indicator",
    title: "Hide, show or remove a saved indicator slot",
    description: "Set a saved indicator slot hidden or shown, or remove it, on an exact tab and pane, whatever its kind: native or script, the trader's own included. Operator-attached script overlays are not saved slots: remove them with indicator.script.detach. Slot IDs come from analysis.indicators or indicator.native.list. Hiding keeps the indicator and its settings; removal has no undo. Requires explicit cockpit.indicators consent, the same as indicator.native.edit; on a native slot it answers as that call's set_hidden and remove do. Close settings before control edits. Script plot style is not settable here.",
    permissions: &[COCKPIT_PERMISSION_ID, COCKPIT_INDICATORS_PERMISSION_ID],
    stale_input_safety: Some(
        "Exact pane and slot identities are validated. Hiding sets an explicit state, so a repeat changes nothing, and a keyed retry replays the original answer. A slot ID can be reused after the pane rebuilds, so re-read analysis.indicators before resending a removal without its key.",
    ),
    posture: Posture {
        idempotency: IdempotencyPolicy::Optional,
        ..INDICATORS
    },
    pagination: None,
};
pub const LIST: Spec = Spec {
    id: LIST_CAPABILITY_ID,
    module: "indicator",
    title: "List native indicators and committed settings",
    description: "Lists the native catalog and a bounded page (1..64) of attached native slots on an exact pane, including committed inputs, hidden state, plot overrides and worker readiness. Does not open settings or modify the chart.",
    permissions: &["observe", "observe.indicators"],
    stale_input_safety: None,
    posture: READ,
    pagination: None,
};
pub const READBACKS: &[crate::readback::Readback] = &[
    crate::readback::journal(
        EDIT_CAPABILITY_ID,
        IdempotencyPolicy::Required,
        EVENT,
        "payload.native_indicator.slot_id",
        "the event names the created or edited slot; indicator.native.list reads committed settings",
        &["an_edit_is_validated_before_it_is_applied_and_journaled_once"],
    ),
    crate::readback::journal(
        SLOT_SET_CAPABILITY_ID,
        IdempotencyPolicy::Optional,
        SLOT_EVENT,
        "payload.indicator_slot.slot_id",
        "the event names the slot set; analysis.indicators reads its hidden state and presence",
        &[
            "a_script_slot_hides_and_shows",
            "every_reachable_optional_row_replays_a_dropped_answer_and_begins_once",
        ],
    )
    .replays_stateful(),
];

/// The shared owner hands over saved documents, never preview inputs.
pub fn capture(
    input: ListInput,
    saved: Vec<(u64, quantick_stores::indicator_state::SavedIndicator, bool)>,
) -> Result<ListResult, WireError> {
    use quantick_stores::indicator_state::{SavedInputExt, SavedKind};
    if input.limit == 0 || input.limit > MAX_PAGE {
        return Err(WireError::PageLimit);
    }
    let entries: Vec<_> = saved
        .into_iter()
        .filter_map(|(slot, entry, loaded)| {
            let SavedKind::Native { id } = entry.kind else {
                return None;
            };
            let native = quantick_indicators::native::native(&id)?;
            Some(Entry {
                slot_id: WireU64::new(slot),
                native_id: id,
                hidden: entry.hidden,
                inputs: native
                    .default_inputs()
                    .iter()
                    .enumerate()
                    .map(|(i, s)| {
                        (
                            s.name().into(),
                            Value::from_input(
                                &entry
                                    .inputs
                                    .get(i)
                                    .and_then(|v| v.to_value())
                                    .unwrap_or_else(|| s.default_value()),
                            ),
                        )
                    })
                    .collect(),
                plot_styles: entry
                    .plot_styles
                    .iter()
                    .map(|s| PlotStyle {
                        visible: s.visible,
                        color: s.color,
                        width: s.width.map(|w| w as f32),
                    })
                    .collect(),
                loaded,
            })
        })
        .collect();
    let total = entries.len();
    let next = input.offset.saturating_add(input.limit);
    Ok(ListResult {
        target: input.target,
        catalog: catalog(),
        entries: entries
            .into_iter()
            .skip(input.offset)
            .take(input.limit)
            .collect(),
        total,
        next_offset: (next < total).then_some(next),
    })
}
/// A fully validated effect, dispatched through the same UI persistence path.
pub enum Prepared {
    Add(String),
    Inputs(Vec<InputValue>),
    Style(usize, PlotStyle),
    Hidden(bool),
    Remove,
}
#[expect(
    clippy::unreachable,
    reason = "`Add` is prepared and returned before the match that rules it out"
)]
pub fn prepare(
    operation: Operation,
    entry: Option<&Entry>,
    settings_open: bool,
) -> Result<Prepared, WireError> {
    if settings_open {
        return Err(WireError::SettingsOpen);
    }
    if let Operation::Add { native_id } = operation {
        quantick_indicators::native::native(&native_id).ok_or(WireError::UnknownNative)?;
        return Ok(Prepared::Add(native_id));
    }
    let entry = entry.ok_or(WireError::UnknownSlot)?;
    Ok(match operation {
        Operation::SetInputs { values, .. } => {
            let saved = inputs(&entry.native_id, &[], &entry.inputs)?;
            Prepared::Inputs(inputs(&entry.native_id, &saved, &values)?)
        }
        Operation::SetPlotStyle { plot, style, .. } => {
            style.validate()?;
            let native = quantick_indicators::native::native(&entry.native_id)
                .ok_or(WireError::UnknownNative)?;
            if plot >= native.build().descriptor().plots.len() {
                return Err(WireError::UnknownPlot);
            }
            if !entry.loaded {
                return Err(WireError::NotLoaded);
            }
            Prepared::Style(plot, style)
        }
        Operation::SetHidden { hidden, .. } => {
            slot_effect(SlotOp::SetHidden { hidden }, entry.loaded)?
        }
        Operation::Remove { .. } => slot_effect(SlotOp::Remove {}, entry.loaded)?,
        Operation::Add { .. } => unreachable!("add was prepared above"),
    })
}
/// Validate a slot operation on a slot of any kind: `loaded` is `None` when
/// the pane holds no such slot. The native edit's visibility and removal
/// take the same rule, so both calls answer alike on a native slot.
pub fn prepare_slot(
    op: SlotOp,
    loaded: Option<bool>,
    settings_open: bool,
) -> Result<Prepared, WireError> {
    if settings_open {
        return Err(WireError::SettingsOpen);
    }
    slot_effect(op, loaded.ok_or(WireError::NotSavedSlot)?)
}
fn slot_effect(op: SlotOp, loaded: bool) -> Result<Prepared, WireError> {
    Ok(match op {
        SlotOp::SetHidden { .. } if !loaded => return Err(WireError::NotLoaded),
        SlotOp::SetHidden { hidden } => Prepared::Hidden(hidden),
        SlotOp::Remove {} => Prepared::Remove,
    })
}

#[cfg(test)]
#[path = "native_indicator_tests.rs"]
mod wire_tests;
