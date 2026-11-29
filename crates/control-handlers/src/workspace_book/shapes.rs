//! The workspace book's names and wire shapes: the capability IDs, the
//! journal kinds and refusal codes a caller branches on, each call's input
//! and answer, and the documents they publish.

use quantick_control::schema::schema_document;
use quantick_control::wire::WireU64;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::wire::workspace::WorkspaceColourDto;

pub const TAB_WORKSPACE_SET_CAPABILITY_ID: &str = "tab.workspace.set";
pub const WORKSPACE_SAVE_TO_CAPABILITY_ID: &str = "workspace.save_to";
pub const WORKSPACE_REVERT_CAPABILITY_ID: &str = "workspace.revert";
pub const WORKSPACE_REVERT_UNDO_CAPABILITY_ID: &str = "workspace.revert.undo";
pub const WORKSPACE_SAVE_AS_CAPABILITY_ID: &str = "workspace.save_as";
pub const WORKSPACE_NEW_CAPABILITY_ID: &str = "workspace.new";
pub const WORKSPACE_AUTOSAVE_SET_CAPABILITY_ID: &str = "workspace.autosave.set";
pub const WORKSPACE_RENAME_CAPABILITY_ID: &str = "workspace.rename";
pub const WORKSPACE_COLOUR_SET_CAPABILITY_ID: &str = "workspace.colour.set";
pub const WORKSPACE_LIST_CAPABILITY_ID: &str = "workspace.list";
pub const TAB_CLOSE_CAPABILITY_ID: &str = "tab.close";
pub const WORKSPACE_DELETE_CAPABILITY_ID: &str = "workspace.delete";

/// A tab moved to another workspace.
pub const TAB_WORKSPACE_SET_EVENT_KIND: &str = "workspace.tab_set";
/// A recipe reached the disk, by Save to or Save as.
pub const WORKSPACE_SAVED_EVENT_KIND: &str = "workspace.saved";
/// A new, empty workspace reached the disk and a tab moved onto it.
pub const WORKSPACE_CREATED_EVENT_KIND: &str = "workspace.created";
/// A tab's edits were dropped.
pub const WORKSPACE_REVERTED_EVENT_KIND: &str = "workspace.reverted";
/// The edits a revert dropped came back.
pub const WORKSPACE_REVERT_UNDONE_EVENT_KIND: &str = "workspace.revert_undone";
/// A new name reached the disk.
pub const WORKSPACE_RENAMED_EVENT_KIND: &str = "workspace.renamed";
/// A deletion reached the disk.
pub const WORKSPACE_DELETED_EVENT_KIND: &str = "workspace.deleted";
/// Journaled when autosave turns on or off.
pub const WORKSPACE_AUTOSAVE_SET_EVENT_KIND: &str = "workspace.autosave_set";
pub use crate::wire::workspace::WORKSPACE_COLOUR_SET_EVENT_KIND;
/// Journaled when `tab.close` closes a tab.
pub const TAB_CLOSED_EVENT_KIND: &str = "workspace.tab_closed";
/// `tab.close` without `save` on a tab holding edits, autosave off: nothing
/// closes, and `details` names the workspace, the followers and the changes.
pub const UNSAVED_EDITS_CODE: &str = "workspace.unsaved_edits";
/// The last tab of the window cannot close.
pub const LAST_TAB_CODE: &str = "workspace.last_tab";

/// The `details.code` of a write that did not reach the disk.
pub const WRITE_FAILED_CODE: &str = "workspace.write_failed";
/// The `details.code` of a call naming a tab whose charts are still being
/// built: `control.capability_unavailable`, retryable, nothing changed.
pub const TAB_NOT_READY_CODE: &str = "workspace.tab_not_ready";

/// Put a tab on a workspace.
#[derive(Debug, Clone, Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct TabWorkspaceSetInput {
    /// The tab. Left out, the one on screen.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tab_id: Option<WireU64>,
    pub name: String,
    /// What becomes of unsaved edits the switch would drop. Left out, such a
    /// switch refuses with `workspace.unsaved_edits` and changes nothing; to
    /// keep them, `workspace.save_to` writes them first, behind the desk's
    /// consent this call does not ask for.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub edits: Option<SwitchEdits>,
}

/// What a switch does with the edits it would drop.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum SwitchEdits {
    /// Switch and let them go.
    Discard,
}

/// The tab, and whether unsaved edits were dropped by the switch.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize, JsonSchema)]
pub struct TabWorkspaceSetResult {
    pub tab_id: WireU64,
    pub workspace: String,
    /// `false` for a repeat, which keeps any edits.
    pub changed: bool,
    pub dropped_edits: bool,
}

/// A call about one tab's copy.
#[derive(Debug, Clone, Copy, Default, Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct WorkspaceTabInput {
    /// The tab. Left out, the one on screen.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tab_id: Option<WireU64>,
}

/// Make a new workspace of a tab's copy.
#[derive(Debug, Clone, Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct WorkspaceSaveAsInput {
    /// The tab. Left out, the one on screen.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tab_id: Option<WireU64>,
    pub name: String,
    /// A preset's name or `#RRGGBB`. Left out, the next free colour.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub colour: Option<String>,
}

/// Make a new, empty workspace and put a tab on it.
#[derive(Debug, Clone, Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(extend("x-idempotency-key-unless-named-by" = "name"))]
pub struct WorkspaceNewInput {
    /// The tab. Left out, the one on screen.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tab_id: Option<WireU64>,
    /// Omitted or blank chooses the next Workspace N.
    #[serde(default)]
    pub name: String,
    /// A preset's name or `#RRGGBB`. Left out, the next free colour.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub colour: Option<String>,
    /// Initial interval on every chart; omitted uses the current time interval or 5m.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timeframe_ms: Option<WireU64>,
    /// Number of timeframe charts, from the registered 1-8 chart presets.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub charts: Option<usize>,
}

/// The new workspace as stored, and whether the tab's edits were dropped.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize, JsonSchema)]
pub struct WorkspaceNewResult {
    pub tab_id: WireU64,
    pub workspace: String,
    pub dropped_edits: bool,
}

/// What a save did.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize, JsonSchema)]
pub struct WorkspaceSaveResult {
    pub workspace: String,
    /// `false` for a repeat, which writes nothing.
    pub changed: bool,
    /// The other tabs whose charts followed the new recipe. A tab with edits
    /// of its own keeps them and is not listed.
    pub tabs_changed: Vec<WireU64>,
}

/// What a revert, or its undo, did.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize, JsonSchema)]
pub struct WorkspaceRevertResult {
    pub tab_id: WireU64,
    pub workspace: String,
    pub changed: bool,
}

/// Turn "auto save layout changes" on or off.
#[derive(Debug, Clone, Copy, Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct WorkspaceAutosaveInput {
    pub on: bool,
}

/// The setting as it now stands, and the saves turning it on made at once.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize, JsonSchema)]
pub struct WorkspaceAutosaveResult {
    pub auto_save: bool,
    /// `false` for a repeat, which writes nothing.
    pub changed: bool,
    /// One per tab that held edits when autosave turned on.
    pub saved: Vec<WorkspaceSaveResult>,
}

/// Close a market tab.
#[derive(Debug, Clone, Copy, Default, Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct TabCloseInput {
    /// The tab. Left out, the one on screen.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tab_id: Option<WireU64>,
    /// What to do with held edits: `true` saves them to the workspace first,
    /// `false` drops them. Left out on a tab holding edits, nothing closes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub save: Option<bool>,
}

/// The tab that closed, and the save made first when asked.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize, JsonSchema)]
pub struct TabCloseResult {
    pub tab_id: WireU64,
    pub saved: Option<WorkspaceSaveResult>,
}

/// Rename a workspace.
#[derive(Debug, Clone, Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct WorkspaceRenameInput {
    pub name: String,
    pub to: String,
}

/// The name in force.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize, JsonSchema)]
pub struct WorkspaceRenameResult {
    pub workspace: String,
    /// `false` when the name already read so.
    pub changed: bool,
}

/// Delete a workspace.
#[derive(Debug, Clone, Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct WorkspaceDeleteInput {
    pub name: String,
}

/// What a delete did.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize, JsonSchema)]
pub struct WorkspaceDeleteResult {
    /// Always `true`: a name no workspace has is refused with `workspace.unknown`.
    pub changed: bool,
    /// Every tab moved to `Default`.
    pub moved: Vec<WireU64>,
    /// The moved tabs that kept their edits, marked `Default •`.
    pub kept_edits: Vec<WireU64>,
    /// Until when `workspace.delete.undo` takes it back. Additive.
    #[serde(default)]
    pub undo_until_unix_ms: Option<i64>,
}

/// Give a workspace a colour: a preset's name or a custom `#RRGGBB`.
#[derive(Debug, Clone, Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct WorkspaceColourSetInput {
    pub name: String,
    /// A preset's name in any case (`sky`, `slate`, ...) or `#RRGGBB`.
    pub colour: String,
    /// Take a colour another workspace holds, giving it this one's own.
    #[serde(default)]
    pub swap: bool,
}

/// The colour the workspace now holds, and the workspace it swapped with.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize, JsonSchema)]
pub struct WorkspaceColourSetResult {
    pub workspace: String,
    pub colour: WorkspaceColourDto,
    /// `false` when the workspace already held it: nothing is written.
    pub changed: bool,
    /// The workspace that held the colour, with `swap`.
    pub swapped_with: Option<String>,
    /// The colour `swapped_with` holds now: the one the workspace gave up.
    #[serde(default)]
    pub holder_colour: Option<WorkspaceColourDto>,
    /// What the colour warns; none blocks. Additive.
    #[serde(default)]
    pub warnings: Vec<crate::wire::workspace_colour::ColourWarningDto>,
}

/// Takes nothing: every workspace is listed.
#[derive(Debug, Clone, Copy, Default, Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct WorkspaceListInput {}

/// One workspace and the tabs using it.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize, JsonSchema)]
pub struct WorkspaceEntry {
    pub name: String,
    /// One line: the panes, each context pane's interval and the indicator
    /// count, e.g. `Time 1m · Flow · 3 ind`.
    pub summary: String,
    pub tabs: Vec<WireU64>,
    /// Its colour. Additive: absent from a build that predates colours.
    #[serde(default)]
    pub colour: Option<WorkspaceColourDto>,
}

/// Every workspace, `Default` first, then by name.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize, JsonSchema)]
pub struct WorkspaceListResult {
    pub workspaces: Vec<WorkspaceEntry>,
}

/// Published schemas of the workspace book.
pub fn documents() -> Vec<(&'static str, serde_json::Value)> {
    vec![
        schema_document::<TabWorkspaceSetInput>("tab-workspace-set-input-v1.schema.json"),
        schema_document::<TabWorkspaceSetResult>("tab-workspace-set-result-v1.schema.json"),
        schema_document::<WorkspaceTabInput>("workspace-tab-input-v1.schema.json"),
        schema_document::<WorkspaceSaveAsInput>("workspace-save-as-input-v1.schema.json"),
        schema_document::<WorkspaceSaveResult>("workspace-save-result-v1.schema.json"),
        schema_document::<WorkspaceRevertResult>("workspace-revert-result-v1.schema.json"),
        schema_document::<WorkspaceAutosaveInput>("workspace-autosave-input-v1.schema.json"),
        schema_document::<WorkspaceAutosaveResult>("workspace-autosave-result-v1.schema.json"),
        schema_document::<TabCloseInput>("tab-close-input-v1.schema.json"),
        schema_document::<TabCloseResult>("tab-close-result-v1.schema.json"),
        schema_document::<WorkspaceRenameInput>("workspace-rename-input-v1.schema.json"),
        schema_document::<WorkspaceRenameResult>("workspace-rename-result-v1.schema.json"),
        schema_document::<WorkspaceDeleteInput>("workspace-delete-input-v1.schema.json"),
        schema_document::<WorkspaceDeleteResult>("workspace-delete-result-v1.schema.json"),
        schema_document::<WorkspaceColourSetInput>("workspace-colour-set-input-v1.schema.json"),
        schema_document::<WorkspaceColourSetResult>("workspace-colour-set-result-v1.schema.json"),
        schema_document::<WorkspaceListInput>("workspace-list-input-v1.schema.json"),
        schema_document::<WorkspaceListResult>("workspace-list-result-v1.schema.json"),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    use quantick_stores::workspaces::WorkspaceColour;
    use serde_json::json;

    #[test]
    fn a_tab_is_optional_and_a_stranger_is_refused() {
        let input: WorkspaceTabInput = serde_json::from_value(json!({})).unwrap();
        assert_eq!(input.tab_id, None);
        assert!(serde_json::from_value::<WorkspaceTabInput>(json!({"tab": 1})).is_err());
        assert!(serde_json::from_value::<WorkspaceSaveAsInput>(json!({})).is_err());
        let unnamed: WorkspaceNewInput = serde_json::from_value(json!({})).unwrap();
        assert!(unnamed.name.is_empty());
        let new: WorkspaceNewInput = serde_json::from_value(json!({"name": "Blank"})).unwrap();
        assert_eq!((new.tab_id, new.name.as_str()), (None, "Blank"));
    }

    /// The call names a preset or a hex code; `swap` defaults to false. The
    /// words themselves are judged by the handler, which answers
    /// `workspace.colour_invalid`.
    #[test]
    fn the_colour_call_takes_a_word_and_an_optional_swap() {
        let input: WorkspaceColourSetInput =
            serde_json::from_value(json!({"name": "Scalp", "colour": "sky"})).unwrap();
        assert_eq!((input.colour.as_str(), input.swap), ("sky", false));
        let input: WorkspaceColourSetInput =
            serde_json::from_value(json!({"name": "Scalp", "colour": "#3A7BD5", "swap": true}))
                .unwrap();
        assert_eq!((input.colour.as_str(), input.swap), ("#3A7BD5", true));
        for refused in [
            json!({"name": "Scalp"}),
            json!({"name": "Scalp", "colour": "sky", "share": true}),
        ] {
            assert!(serde_json::from_value::<WorkspaceColourSetInput>(refused).is_err());
        }
    }

    /// A preset reads its name, index and both values; a custom colour its
    /// hex, the same in both themes.
    #[test]
    fn a_colour_on_the_wire_names_itself_and_its_values() {
        let sky = WorkspaceColour::preset(2).unwrap();
        assert_eq!(
            json!(WorkspaceColourDto::from(sky)),
            json!({"preset": "sky", "index": 2, "light": "#1F86BF", "dark": "#5DBDEB"})
        );
        let custom = WorkspaceColour::Custom([0x3A, 0x7B, 0xD5]);
        assert_eq!(
            json!(WorkspaceColourDto::from(custom)),
            json!({"custom": "#3A7BD5", "light": "#3A7BD5", "dark": "#3A7BD5"})
        );
    }
}
