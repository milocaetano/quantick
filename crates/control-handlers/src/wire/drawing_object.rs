//! Editing a drawing that already exists, by id: rename, lock, hide, bring to
//! front; and the pane-wide show all and unlock all. Shared by automation and,
//! later, the drawing menu.

use quantick_control_host::authority::{COCKPIT_PERMISSIONS, DURABLE, Spec};
use schemars::JsonSchema;

use crate::wire::readback::{EVERY_OPTIONAL_TEST, Expect, Readback, journal};
use quantick_control::annotation::ANNOTATE_MODULE_ID;
use quantick_control::error::ControlError;
use quantick_control::registry::IdempotencyPolicy::Optional;
use quantick_control::wire::WireU64;
use serde::{Deserialize, Serialize};

pub const DRAWING_OBJECT_CAPABILITY_ID: &str = "annotate.drawing.set";

pub const DRAWING_OBJECT_EVENT_KIND: &str = "annotate.drawing.changed";

pub const PANE_DRAWINGS_CAPABILITY_ID: &str = "annotate.drawings.set_all";

pub const PANE_DRAWINGS_EVENT_KIND: &str = "annotate.drawings.changed";

/// The longest name, in characters, a call may give a drawing.
pub const MAX_DRAWING_NAME_CHARS: usize = 64;

/// What `annotate.drawing.set` does to one drawing.
#[derive(Clone, Debug, Deserialize, Serialize, JsonSchema)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
pub enum DrawingOp {
    /// Name it. Only a drawing this caller placed: the trader's own names
    /// are their words.
    Rename {
        name: String,
    },
    SetLocked {
        locked: bool,
    },
    SetHidden {
        hidden: bool,
    },
    /// Make it the topmost object, painted last and hit first.
    BringToFront,
}

impl DrawingOp {
    /// The action's wire name, which the result and journal carry instead of
    /// the op: a name is never published.
    #[must_use]
    pub const fn action(&self) -> &'static str {
        match self {
            Self::Rename { .. } => "rename",
            Self::SetLocked { .. } => "set_locked",
            Self::SetHidden { .. } => "set_hidden",
            Self::BringToFront => "bring_to_front",
        }
    }
}

/// What `annotate.drawings.set_all` does to every drawing the pane owns.
#[derive(Clone, Copy, Debug, Deserialize, Serialize, JsonSchema)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
pub enum PaneOp {
    /// Lift the pane's hide-all; each drawing's own eye stays as it is.
    ShowAll,
    /// Unlock every drawing the pane owns.
    UnlockAll,
}

impl PaneOp {
    #[must_use]
    pub const fn action(self) -> &'static str {
        match self {
            Self::ShowAll => "show_all",
            Self::UnlockAll => "unlock_all",
        }
    }
}

#[derive(Clone, Debug, Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct DrawingObjectInput {
    /// The tab holding the drawing, as `analysis.drawings` lists it.
    pub tab_id: WireU64,
    /// The pane holding the drawing on that tab, as `analysis.drawings`
    /// lists it. A drawing id is unique only within its pane.
    pub pane_id: WireU64,
    /// The drawing, by the `drawing_id` `analysis.drawings` lists.
    pub drawing_id: WireU64,
    pub op: DrawingOp,
}

#[derive(Clone, Debug, Deserialize, Serialize, JsonSchema)]
pub struct DrawingObjectResult {
    pub drawing_id: WireU64,
    pub tab_id: WireU64,
    pub pane_id: WireU64,
    /// The op's `action`.
    pub action: String,
    /// The drawing's lock as it stands after the call.
    pub locked: bool,
    /// The drawing's own eye as it stands after the call.
    pub hidden: bool,
    /// Whether the call moved it; `false` when it already stood there.
    pub changed: bool,
}

#[derive(Clone, Debug, Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct PaneDrawingsInput {
    /// The tab holding the pane, as `analysis.drawings` lists it.
    pub tab_id: WireU64,
    /// The pane, as `analysis.drawings` lists it.
    pub pane_id: WireU64,
    pub op: PaneOp,
}

#[derive(Clone, Debug, Deserialize, Serialize, JsonSchema)]
pub struct PaneDrawingsResult {
    pub tab_id: WireU64,
    pub pane_id: WireU64,
    /// The op's `action`.
    pub action: String,
    /// Whether the call moved anything; `false` when all already stood there.
    pub changed: bool,
}

impl DrawingObjectInput {
    /// The refusal for an id the named pane does not show.
    #[must_use]
    pub fn unknown_drawing(&self) -> ControlError {
        ControlError::invalid_request(format!(
            "pane {} on tab {} holds no drawing with id {}",
            self.pane_id.get(),
            self.tab_id.get(),
            self.drawing_id.get()
        ))
    }
}

/// The refusal for a lock of a drawing another layout lends this pane through
/// "All windows": the unlock-all and lock-all of this pane leave it too.
#[must_use]
pub fn lent_by_another_layout() -> ControlError {
    let mut error = ControlError::invalid_request(
        "this drawing belongs to another layout, which shows it here through All windows; lock it there",
    );
    error.context.details = Some(serde_json::json!({ "reason": "lent_by_another_layout" }));
    error.context.next_steps = vec![
        "Switch to the layout the drawing's `layout_id` names (layout.tab.switch) and lock it there.".to_owned(),
    ];
    error
}

/// `annotate.drawing.set`: one drawing's lock, eye, name or place on top.
pub const DRAWING_OBJECT: Spec = Spec {
    id: DRAWING_OBJECT_CAPABILITY_ID,
    module: ANNOTATE_MODULE_ID,
    title: "Edit one drawing",
    description: "Edits one existing drawing, named by the `tab_id`, `pane_id` and `drawing_id` analysis.drawings lists (a drawing id is unique only within its pane, and a pane lists only what its layout shows). `op.action`: `set_locked` with `locked`, `set_hidden` with `hidden` (its own eye; the pane's hide-all is annotate.drawings.set_all), `bring_to_front` (topmost: painted last, hit first), or `rename` with `name` (trimmed, 1 to 64 characters). Each is one undo step, saved with the workspace; analysis.drawings reads back `locked`, `hidden`, `user_label_present` and the list order, never the name. Rename reaches only a drawing this caller placed (`author` names it): the trader's own is refused with control.permission_denied (`reason` `drawn_by_the_trader`). Refused with control.invalid_request: an id the named pane does not show, a blank or overlong name, and a lock of a drawing another layout lends through All windows (`reason` `lent_by_another_layout`). `changed` is false when the drawing already stood as asked.",
    permissions: COCKPIT_PERMISSIONS,
    stale_input_safety: Some(
        "Every op names the state it wants rather than flipping it; repeating it is harmless and the result reads `changed: false`.",
    ),
    posture: DURABLE,
    pagination: None,
};

/// `annotate.drawings.set_all`: the pane's show all and unlock all.
pub const PANE_DRAWINGS: Spec = Spec {
    id: PANE_DRAWINGS_CAPABILITY_ID,
    module: ANNOTATE_MODULE_ID,
    title: "Show or unlock every drawing on a pane",
    description: "Acts on every drawing of the pane named by the `tab_id` and `pane_id` analysis.drawings lists. `op.action`: `show_all` lifts the pane's hide-all (read back as `layer_hidden`; each drawing's own eye stays), `unlock_all` unlocks every drawing the pane owns (a drawing another layout lends through All windows stays as that layout left it). One undo step, saved with the workspace; `changed` is false when everything already stood as asked.",
    permissions: COCKPIT_PERMISSIONS,
    stale_input_safety: Some(
        "Both ops name the state they want; repeating one is harmless and the result reads `changed: false`.",
    ),
    posture: DURABLE,
    pagination: None,
};

/// How a client reconciles an interrupted edit of drawings.
pub const READBACKS: &[Readback] = &[
    journal(
        DRAWING_OBJECT_CAPABILITY_ID,
        Optional,
        DRAWING_OBJECT_EVENT_KIND,
        "payload.drawing_object.action",
        "an event after the pre-call cursor names the requested `drawing_id` and `action`",
        &[EVERY_OPTIONAL_TEST],
    )
    .replays_stateful(),
    journal(
        PANE_DRAWINGS_CAPABILITY_ID,
        Optional,
        PANE_DRAWINGS_EVENT_KIND,
        "payload.pane_drawings.action",
        "an event after the pre-call cursor names the requested `pane_id` and `action`",
        &[EVERY_OPTIONAL_TEST],
    )
    .replays(
        1,
        Expect::Moves,
        r#"{"tab_id": {tab_id}, "pane_id": {pane_id}, "op": {"action": "unlock_all"}}"#,
    ),
];
