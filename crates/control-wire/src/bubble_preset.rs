//! Whole bubble looks, shared with the Bubbles settings picker.
use quantick_control::{registry::IdempotencyPolicy, wire::WireU64};
use quantick_control_host::authority::{
    DURABLE, LAYOUT_PERMISSIONS, ORDERFLOW_BUBBLES_SCOPE_ID, ORDERFLOW_MODULE_ID, READ, Spec,
};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

pub const BUBBLE_PRESET_CAPABILITY_ID: &str = "orderflow.bubbles.preset.apply";
pub const BUBBLE_PRESETS_LIST_CAPABILITY_ID: &str = "orderflow.bubbles.presets.list";
pub const BUBBLE_RESET_CAPABILITY_ID: &str = "orderflow.bubbles.reset";
pub const MAX_PRESETS: usize = quantick_stores::bubble_look::PRESET_PAGE_MAX;

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ApplyInput {
    pub tab_id: WireU64,
    pub pane_id: WireU64,
    /// Exact name returned by orderflow.bubbles.presets.list.
    pub preset: String,
}

/// The pane whose bubble look returns to its asset's factory preset.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ResetInput {
    pub tab_id: WireU64,
    pub pane_id: WireU64,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ApplyResult {
    pub tab_id: WireU64,
    pub pane_id: WireU64,
    pub changed: bool,
    pub preset: String,
    pub native_tape_requested: bool,
    pub native_tape: bool,
    pub stable_size: bool,
    pub depth_time_averaging: bool,
    pub forward_book_preview: bool,
    pub tick_bubbles: Option<crate::tick_bubbles::TickBubblesSnapshot>,
    pub asset: Option<BubbleAssetSnapshot>,
}

/// The asset a pane's bubble settings belong to.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct BubbleAssetSnapshot {
    /// The asset's key: the feed config's `symbol_bubble_presets` key that
    /// names the symbol (`WIN*` covers every mini index contract), or the
    /// symbol itself.
    pub key: String,
    /// Where the settings came from: `stored` (changed for this asset; see
    /// `saved`), `declared` (the preset the feed config declares) or
    /// `default` (the presets file's active look).
    pub source: String,
    /// The preset the look on screen started from.
    pub preset: String,
    /// The asset's "Save changes for this asset" (default on), the same in
    /// every tab on it; `orderflow.bubbles.save_changes.set` switches it.
    /// Off, a change stays on the pane it was made on for this session — not
    /// stored, not shown in other tabs on the asset, which show the stored
    /// settings — and `saved` is `false` while one is on screen. Switched on
    /// again, the switching pane's settings are stored for the asset, unless
    /// its stored settings changed since that pane last showed them: then
    /// the pane wears those instead (the action's result `screen` says
    /// which).
    #[serde(default = "save_changes_default")]
    pub save_changes: bool,
    /// Whether the store file holds the settings this pane shows. `false`
    /// until the next frame writes a change, while the file cannot be read
    /// or written — they are kept in memory, retried, for this run only —
    /// and while saving is off and a change is on screen.
    pub saved: bool,
    /// Why they are not saved; absent when they are.
    #[serde(default)]
    pub save_error: Option<String>,
}

const fn save_changes_default() -> bool {
    true
}

impl BubbleAssetSnapshot {
    /// The asset `binding` keeps a pane's settings for, wearing the look
    /// that started from `preset`.
    #[must_use]
    pub fn of(binding: &quantick_stores::bubble_asset_store::AssetBinding, preset: &str) -> Self {
        let unsaved = binding.unsaved();
        Self {
            key: binding.key().to_owned(),
            source: binding.source().as_str().to_owned(),
            preset: preset.to_owned(),
            save_changes: binding.saves_changes(),
            saved: unsaved.is_none(),
            save_error: unsaved,
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ListInput {
    pub tab_id: WireU64,
    pub pane_id: WireU64,
    pub offset: WireU64,
    #[schemars(range(min = 1, max = MAX_PRESETS))]
    pub limit: usize,
    /// Required on continuation pages; restart at offset zero after a reload.
    pub revision: Option<String>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ListResult {
    pub tab_id: WireU64,
    pub pane_id: WireU64,
    pub preset: String,
    #[schemars(length(max = MAX_PRESETS))]
    pub names: Vec<String>,
    pub total: WireU64,
    pub revision: String,
    pub next_offset: Option<WireU64>,
}

/// Why a preset page request is refused.
#[derive(Debug)]
pub enum PageError {
    OffsetTooLarge,
    Digest(quantick_control::canonical::CanonicalJsonError),
    StaleContinuation,
    Store(quantick_stores::StoreError),
}

impl std::fmt::Display for PageError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::OffsetTooLarge => f.write_str("Preset offset is too large"),
            Self::Digest(error) => error.fmt(f),
            Self::StaleContinuation => f.write_str(
                "Preset catalog changed or continuation revision is missing; restart at offset zero",
            ),
            Self::Store(error) => error.fmt(f),
        }
    }
}

impl std::error::Error for PageError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::OffsetTooLarge | Self::StaleContinuation => None,
            Self::Digest(error) => Some(error),
            Self::Store(error) => Some(error),
        }
    }
}

pub fn page(
    input: &ListInput,
    look: &quantick_stores::bubble_look::BubbleLook,
) -> Result<ListResult, PageError> {
    let offset = usize::try_from(input.offset.get()).map_err(|_| PageError::OffsetTooLarge)?;
    let revision = quantick_control::canonical::canonical_digest(&serde_json::json!(
        look.presets()
            .looks()
            .map(|preset| &preset.name)
            .collect::<Vec<_>>()
    ))
    .map_err(PageError::Digest)?;
    if (offset != 0 && input.revision.is_none())
        || input
            .revision
            .as_ref()
            .is_some_and(|value| value != &revision)
    {
        return Err(PageError::StaleContinuation);
    }
    let names = look
        .preset_page(offset, input.limit)
        .map_err(PageError::Store)?;
    let total = look.presets().looks().count();
    let next = offset + names.len();
    Ok(ListResult {
        tab_id: input.tab_id,
        pane_id: input.pane_id,
        preset: look.look_name().to_owned(),
        names,
        revision,
        total: WireU64::new(total as u64),
        next_offset: (next < total).then(|| WireU64::new(next as u64)),
    })
}

pub const BUBBLE_PRESET_APPLY: Spec = Spec {
    id: BUBBLE_PRESET_CAPABILITY_ID,
    module: ORDERFLOW_MODULE_ID,
    title: "Apply whole bubble preset",
    description: "Applies or reapplies an exact named whole look through the Bubbles picker owner. Discover names with orderflow.bubbles.presets.list. The preset's appearance is applied; layer visibility, the bubble sizes (orderflow.bubbles.size.set), the Tape's window and width, the Trail's own style and whether the Trail shows are preserved (orderflow.bubbles.tick.set and orderflow.tape.view.set change the last two). Changes follow the asset save switch, including session-only changes when off. Read selection and effective policies in orderflow.bubbles; tick-only selection remains independent.",
    permissions: LAYOUT_PERMISSIONS,
    stale_input_safety: Some(
        "Stable tab/pane IDs and exact preset names are checked before mutation. Same-name drift is corrected; identical selection and configuration are a no-op. Keyed retries replay the first answer.",
    ),
    posture: DURABLE,
    pagination: None,
};

pub const BUBBLE_RESET: Spec = Spec {
    id: BUBBLE_RESET_CAPABILITY_ID,
    module: ORDERFLOW_MODULE_ID,
    title: "Reset bubble look to the asset's factory preset",
    description: "Does what the Bubbles settings button reset bubble visuals does: puts back the look a fresh open of the pane's asset shows, tick spheres included. That is the preset the feed config declares for the asset as the shipped presets hold it (never the operator's edited copy of that name); without a shipped declared preset, the look the operator's presets open the asset on. Only the look, the native tape it sets included: the pane's tape-only view stays. A pane with no asset gets the look the presets open on, without tick spheres. preset names the look worn. Changes follow the asset save switch. Read selection and effective policies in orderflow.bubbles.",
    permissions: LAYOUT_PERMISSIONS,
    stale_input_safety: Some(
        "Stable tab/pane IDs are checked before mutation. A pane already on its factory look is a no-op answering changed false. Keyed retries replay the first answer.",
    ),
    posture: DURABLE,
    pagination: None,
};

pub const BUBBLE_PRESETS_LIST: Spec = Spec {
    id: BUBBLE_PRESETS_LIST_CAPABILITY_ID,
    module: ORDERFLOW_MODULE_ID,
    title: "List whole bubble presets",
    description: "Lists 1..64 exact whole-look names for a pane, the presets file's in file order, then the shipped ones it lacks (the settings picker shows those of the asset's venue), with selected name, total and next_offset. Offset starts at zero. Reloading presets may change the order; restart pagination after a reload. This read does not apply or save anything.",
    permissions: &["observe", "observe.orderflow"],
    stale_input_safety: None,
    posture: READ,
    pagination: Some((
        quantick_control::cursor::PaginationConsistency::RevisionLocked,
        MAX_PRESETS,
    )),
};

pub const READBACKS: &[crate::readback::Readback] = &[
    crate::readback::snapshot(
        BUBBLE_PRESET_CAPABILITY_ID,
        IdempotencyPolicy::Optional,
        ORDERFLOW_BUBBLES_SCOPE_ID,
        "tabs[].panes[].bubbles.preset",
        "the addressed pane reports the selected whole look and effective tape policy after application",
        &[crate::readback::EVERY_OPTIONAL_TEST],
    ).replays_stateful(),
    crate::readback::snapshot(
        BUBBLE_RESET_CAPABILITY_ID,
        IdempotencyPolicy::Optional,
        ORDERFLOW_BUBBLES_SCOPE_ID,
        "tabs[].panes[].bubbles.preset",
        "the addressed pane reports the factory look it wears after the reset",
        &[crate::readback::EVERY_OPTIONAL_TEST],
    ).replays_stateful(),
];

/// Published schemas for the bubble configuration family, generated canonically.
pub fn documents() -> Vec<(&'static str, serde_json::Value)> {
    use quantick_control::schema::generated_schema as schema;
    vec![
        (
            "orderflow-bubble-preset-input-v1.schema.json",
            schema::<crate::bubble_preset::ApplyInput>(),
        ),
        (
            "orderflow-bubble-preset-result-v1.schema.json",
            schema::<crate::bubble_preset::ApplyResult>(),
        ),
        (
            "orderflow-bubble-presets-list-input-v1.schema.json",
            schema::<crate::bubble_preset::ListInput>(),
        ),
        (
            "orderflow-bubble-presets-list-result-v1.schema.json",
            schema::<crate::bubble_preset::ListResult>(),
        ),
        (
            "orderflow-tick-bubbles-input-v1.schema.json",
            schema::<crate::tick_bubbles::TickBubblesInput>(),
        ),
        (
            "orderflow-tick-bubbles-result-v1.schema.json",
            schema::<crate::tick_bubbles::TickBubblesResult>(),
        ),
        (
            "orderflow-bubbles-save-changes-input-v1.schema.json",
            schema::<crate::bubble_save::SaveChangesInput>(),
        ),
        (
            "orderflow-bubbles-save-changes-result-v1.schema.json",
            schema::<crate::bubble_save::SaveChangesResult>(),
        ),
    ]
}

#[cfg(test)]
#[path = "bubble_preset_tests.rs"]
mod bubble_preset_tests;
