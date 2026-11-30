//! Whole bubble looks, shared with the Bubbles settings picker.
use quantick_control::{
    registry::{CapabilityDescriptor, EffectPersistence, IdempotencyPolicy},
    wire::WireU64,
};
use quantick_control_host::authority::{
    ORDERFLOW_BUBBLES_SCOPE_ID, ORDERFLOW_MODULE_ID, ReadSpec, read_descriptor,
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
    pub tick_bubbles: Option<crate::wire::tick_bubbles::TickBubblesSnapshot>,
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
    /// The preset the look on screen started from; empty once the panel's
    /// defaults replaced it.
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

pub fn page(
    input: &ListInput,
    look: &quantick_stores::bubble_look::BubbleLook,
) -> Result<ListResult, String> {
    let offset = usize::try_from(input.offset.get()).map_err(|_| "Preset offset is too large")?;
    let revision = quantick_control::canonical::canonical_digest(&serde_json::json!(
        look.presets()
            .presets
            .iter()
            .map(|preset| &preset.name)
            .collect::<Vec<_>>()
    ))
    .map_err(|error| error.to_string())?;
    if (offset != 0 && input.revision.is_none())
        || input
            .revision
            .as_ref()
            .is_some_and(|value| value != &revision)
    {
        return Err(
            "Preset catalog changed or continuation revision is missing; restart at offset zero"
                .to_owned(),
        );
    }
    let names = look.preset_page(offset, input.limit)?;
    let total = look.presets().presets.len();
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

pub fn apply_descriptor() -> CapabilityDescriptor {
    let mut descriptor = crate::wire::layout::transient_descriptor::<ApplyInput, ApplyResult>(
        BUBBLE_PRESET_CAPABILITY_ID,
        ORDERFLOW_MODULE_ID,
        "Apply whole bubble preset",
        "Applies or reapplies an exact named whole look through the Bubbles picker owner. Discover names with orderflow.bubbles.presets.list. Preset tape navigation and appearance are applied; layer visibility is preserved. Changes follow the asset save switch, including session-only changes when off. Read selection and effective policies in orderflow.bubbles; tick-only selection remains independent.",
        "Stable tab/pane IDs and exact preset names are checked before mutation. Same-name drift is corrected; identical selection and configuration are a no-op. Keyed retries replay the first answer.",
    );
    descriptor.persistence = EffectPersistence::Durable;
    descriptor
}

pub fn reset_descriptor() -> CapabilityDescriptor {
    let mut descriptor = crate::wire::layout::transient_descriptor::<ResetInput, ApplyResult>(
        BUBBLE_RESET_CAPABILITY_ID,
        ORDERFLOW_MODULE_ID,
        "Reset bubble look to the asset's factory preset",
        "Does what the Bubbles settings button reset bubble visuals does: puts back the look a fresh open of the pane's asset shows, tick spheres included. That is the preset the feed config declares for the asset as the shipped presets hold it (never the operator's edited copy of that name); without a shipped declared preset, the look the operator's presets open the asset on. Only the look, the native tape it sets included: the pane's tape-only view stays. A pane with no asset gets the code defaults and an empty preset; otherwise preset names the look worn. Changes follow the asset save switch. Read selection and effective policies in orderflow.bubbles.",
        "Stable tab/pane IDs are checked before mutation. A pane already on its factory look is a no-op answering changed false. Keyed retries replay the first answer.",
    );
    descriptor.persistence = EffectPersistence::Durable;
    descriptor
}

pub fn list_descriptor() -> CapabilityDescriptor {
    read_descriptor::<ListInput, ListResult>(&ReadSpec {
        id: BUBBLE_PRESETS_LIST_CAPABILITY_ID,
        module: ORDERFLOW_MODULE_ID,
        title: "List whole bubble presets",
        description: "Lists 1..64 exact whole-look names in picker order for a pane, with selected name, total and next_offset. Offset starts at zero. Reloading presets may change the order; restart pagination after a reload. This read does not apply or save anything.",
        permissions: &["observe", "observe.orderflow"],
        pagination: Some((
            quantick_control::cursor::PaginationConsistency::RevisionLocked,
            MAX_PRESETS,
        )),
    })
}

pub const READBACKS: &[crate::wire::readback::Readback] = &[
    crate::wire::readback::snapshot(
        BUBBLE_PRESET_CAPABILITY_ID,
        IdempotencyPolicy::Optional,
        ORDERFLOW_BUBBLES_SCOPE_ID,
        "tabs[].panes[].bubbles.preset",
        "the addressed pane reports the selected whole look and effective tape policy after application",
        &[crate::wire::readback::EVERY_OPTIONAL_TEST],
    ),
    crate::wire::readback::snapshot(
        BUBBLE_RESET_CAPABILITY_ID,
        IdempotencyPolicy::Optional,
        ORDERFLOW_BUBBLES_SCOPE_ID,
        "tabs[].panes[].bubbles.preset",
        "the addressed pane reports the factory look it wears after the reset, or an empty preset on the code defaults",
        &[crate::wire::readback::EVERY_OPTIONAL_TEST],
    ),
];

/// Published schemas for the bubble configuration family, generated canonically.
pub fn documents() -> Vec<(&'static str, serde_json::Value)> {
    use quantick_control::schema::generated_schema as schema;
    vec![
        (
            "orderflow-bubble-preset-input-v1.schema.json",
            schema::<crate::wire::bubble_preset::ApplyInput>(),
        ),
        (
            "orderflow-bubble-preset-result-v1.schema.json",
            schema::<crate::wire::bubble_preset::ApplyResult>(),
        ),
        (
            "orderflow-bubbles-reset-input-v1.schema.json",
            schema::<crate::wire::bubble_preset::ResetInput>(),
        ),
        (
            "orderflow-bubble-presets-list-input-v1.schema.json",
            schema::<crate::wire::bubble_preset::ListInput>(),
        ),
        (
            "orderflow-bubble-presets-list-result-v1.schema.json",
            schema::<crate::wire::bubble_preset::ListResult>(),
        ),
        (
            "orderflow-tick-bubbles-input-v1.schema.json",
            schema::<crate::wire::tick_bubbles::TickBubblesInput>(),
        ),
        (
            "orderflow-tick-bubbles-result-v1.schema.json",
            schema::<crate::wire::tick_bubbles::TickBubblesResult>(),
        ),
        (
            "orderflow-bubbles-save-changes-input-v1.schema.json",
            schema::<crate::wire::bubble_save::SaveChangesInput>(),
        ),
        (
            "orderflow-bubbles-save-changes-result-v1.schema.json",
            schema::<crate::wire::bubble_save::SaveChangesResult>(),
        ),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    use quantick_stores::{
        bubble_look::BubbleLook,
        bubble_presets::{PresetSource, embedded},
    };

    #[test]
    fn whole_preset_pages_cover_custom_names_and_refuse_stale_or_invalid_continuations() {
        let mut presets = embedded();
        let template = presets.presets[0].clone();
        for index in 0..150 {
            let mut preset = template.clone();
            preset.name = format!("custom {index:03}");
            presets.presets.push(preset);
        }
        let expected: Vec<_> = presets
            .presets
            .iter()
            .map(|preset| preset.name.clone())
            .collect();
        let mut look = BubbleLook::open(
            (presets, PresetSource::Embedded, None),
            &mut quantick_orderflow::HeatmapConfig::default(),
        );
        let mut input = ListInput {
            tab_id: WireU64::new(1),
            pane_id: WireU64::new(2),
            offset: WireU64::new(0),
            limit: 64,
            revision: None,
        };
        let mut names = Vec::new();
        loop {
            let result = page(&input, &look).unwrap();
            assert!(result.names.len() <= 64);
            names.extend(result.names);
            let Some(next) = result.next_offset else {
                break;
            };
            input.offset = next;
            input.revision = Some(result.revision);
        }
        assert_eq!(names, expected);
        input.offset = WireU64::new(1);
        input.revision = None;
        assert!(page(&input, &look).is_err());
        input.offset = WireU64::new(u64::MAX);
        assert!(page(&input, &look).is_err());
        input.offset = WireU64::new(0);
        input.limit = 0;
        assert!(page(&input, &look).is_err());
        input.limit = 65;
        assert!(page(&input, &look).is_err());
        input.limit = 1;
        let result = page(&input, &look).unwrap();
        input.offset = result.next_offset.unwrap();
        input.revision = Some(result.revision);
        look.reload(
            (embedded(), PresetSource::Embedded, None),
            &mut quantick_orderflow::HeatmapConfig::default(),
        );
        assert!(page(&input, &look).is_err());
    }
}
