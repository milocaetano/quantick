//! The cockpit tier's canvas capabilities: rearranging the trader's charts.
//!
//! Every one of these calls the same function the menu and the keyboard call.
//! That is the point rather than a tidiness preference: a capability with its
//! own copy of "apply a layout" would drift from the one a click takes, and
//! the drift would be an assistant and a trader disagreeing about what the
//! canvas is currently showing.
//!
//! They live under the `cockpit` effect, which the `annotator` profile does
//! **not** inherit. The annotate tier's consent text tells the trader that
//! nothing granted there can rearrange their window; a capability that arrived
//! under a grant whose own words deny it would be a trust bug with no surface
//! to find it on.

use quantick_control_host::authority::{DURABLE, LAYOUT_PERMISSIONS, SNAPSHOT_CAPABILITY_ID, Spec};

use quantick_control::{registry::IdempotencyPolicy, wire::WireU64};

use schemars::JsonSchema;

use serde::{Deserialize, Serialize};

use crate::wire::readback::{EVERY_OPTIONAL_TEST, Readback, UNKNOWN_OUTCOME_TEST, snapshot};
use crate::wire::{chart, workspace};
use quantick_control::registry::IdempotencyPolicy::Optional;
/// The module every layout capability belongs to.
pub use quantick_control_host::authority::LAYOUT_MODULE_ID;

pub const APPLY_PRESET_CAPABILITY_ID: &str = "layout.preset.apply";

pub const MOVE_PANE_CAPABILITY_ID: &str = "layout.pane.move";

pub const RESIZE_CAPABILITY_ID: &str = "layout.pane.resize";

pub const COLLAPSE_CAPABILITY_ID: &str = "layout.pane.collapse";

pub const EXPAND_CAPABILITY_ID: &str = "layout.pane.expand";
pub const FLOW_COLLAPSE_CAPABILITY_ID: &str = "layout.flow.collapse";
pub const FLOW_EXPAND_CAPABILITY_ID: &str = "layout.flow.expand";

pub const FOCUS_CAPABILITY_ID: &str = "layout.focus.set";

pub const INTERVAL_CAPABILITY_ID: &str = "layout.pane.set_interval";

pub const BAR_SPEC_CAPABILITY_ID: &str = "layout.pane.set_bar_spec";

pub const TAB_SWITCH_CAPABILITY_ID: &str = "layout.tab.switch";

pub const TAB_CREATE_CAPABILITY_ID: &str = "layout.tab.create";

pub const TAB_RENAME_CAPABILITY_ID: &str = "layout.tab.rename";

/// Which tab a call is about. Omitted means the one the trader is looking at —
/// the same default the chrome's own commands take.
#[derive(Debug, Clone, Copy, Default, Deserialize, Serialize, JsonSchema)]
pub struct TabTarget {
    /// The tab's id, as `observe.workspace` reports it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tab_id: Option<WireU64>,
}

/// Apply a named arrangement from the layout registry.
#[derive(Debug, Clone, Deserialize, Serialize, JsonSchema)]
pub struct ApplyPresetInput {
    #[serde(flatten)]
    pub target: TabTarget,
    /// A preset id from the registry — `describe` lists them.
    pub preset_id: String,
}

/// Move one context chart within the stack.
#[derive(Debug, Clone, Deserialize, Serialize, JsonSchema)]
pub struct MovePaneInput {
    #[serde(flatten)]
    pub target: TabTarget,
    /// The pane's address now. `0` is the flow pane and cannot be moved.
    pub from: WireU64,
    /// Where it should sit.
    pub to: WireU64,
}

/// Set the context column's share of the canvas.
#[derive(Debug, Clone, Deserialize, Serialize, JsonSchema)]
pub struct ResizeInput {
    #[serde(flatten)]
    pub target: TabTarget,
    /// The share, 0..1. Held inside the same floor a drag is held to, so a
    /// call cannot reach a width a hand could not.
    pub fraction: f64,
}

/// Focus one pane: the chart the chrome speaks for and commands land on.
#[derive(Debug, Clone, Deserialize, Serialize, JsonSchema)]
pub struct FocusInput {
    #[serde(flatten)]
    pub target: TabTarget,
    /// The pane's address. `0` is the flow pane.
    pub pane: WireU64,
}

/// Set one context chart's timeframe.
#[derive(Debug, Clone, Deserialize, Serialize, JsonSchema)]
pub struct IntervalInput {
    #[serde(flatten)]
    pub target: TabTarget,
    /// The pane's address. `0` is the flow pane, which the toolbar governs.
    pub pane: WireU64,
    /// The interval in milliseconds.
    pub interval_ms: i64,
}

/// Set any pane's complete alternative-bar rule.
#[derive(Debug, Clone, Deserialize, Serialize, JsonSchema)]
pub struct BarSpecInput {
    #[serde(flatten)]
    pub target: TabTarget,
    /// The pane's address (`0` is the flow pane).
    pub pane: WireU64,
    /// The same stable spelling configuration and workspace files use, such
    /// as `tick:50`, `time:60000`, or `trades:2000`.
    pub spec: String,
}

/// Which layout tab a call is about: by id, by name, or — omitted — the
/// active one. An id and a name that disagree are refused rather than
/// resolved, because a caller that gave both meant both.
#[derive(Debug, Clone, Default, Deserialize, Serialize, JsonSchema)]
pub struct LayoutTabTarget {
    /// The layout's id, as `observe.workspace` reports it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub layout_id: Option<WireU64>,
    /// The layout's name, as the strip shows it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
}

/// Put a layout on one pane.
#[derive(Debug, Clone, Default, Deserialize, Serialize, JsonSchema)]
pub struct SwitchLayoutTabInput {
    #[serde(flatten)]
    pub layout: LayoutTabTarget,
    /// Which tab's pane changes layout. Omitted: the active tab.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tab_id: Option<WireU64>,
    /// The pane's address (`0` the flow pane, `1..` the context stack).
    /// Omitted: the focused pane — the pane the strip's own click switches.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pane: Option<WireU64>,
}

/// Add a layout tab and switch to it.
#[derive(Debug, Clone, Default, Deserialize, Serialize, JsonSchema)]
pub struct CreateLayoutTabInput {
    /// What to call it. Omitted: the first free `Layout N`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
}

/// Rename a layout tab.
#[derive(Debug, Clone, Deserialize, Serialize, JsonSchema)]
pub struct RenameLayoutTabInput {
    #[serde(flatten)]
    pub target: LayoutTabTarget,
    /// The new name.
    pub new_name: String,
}

/// One layout tab, as the strip lists it.
#[derive(Debug, Clone, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct LayoutTabSnapshot {
    pub layout_id: WireU64,
    pub name: String,
    pub active: bool,
    /// How many indicators the layout holds.
    pub indicator_count: WireU64,
}

/// What every layout-tab call answers with: the strip as it now stands.
#[derive(Debug, Clone, Serialize, JsonSchema)]
pub struct LayoutTabResult {
    pub active_layout_id: WireU64,
    pub active_layout_name: String,
    pub layouts: Vec<LayoutTabSnapshot>,
    /// Whether the call changed anything. `false` is a real answer:
    /// switching to the layout already showing is a no-op, not a failure.
    pub changed: bool,
}

/// What every layout call answers with: the arrangement as it now stands.
///
/// Echoed back rather than assumed, so a client never has to guess whether a
/// call it made is the reason the canvas looks the way it does.
#[derive(Debug, Clone, Serialize, JsonSchema)]
pub struct LayoutResult {
    /// The tab that changed.
    pub tab_id: WireU64,
    /// The preset the canvas now matches.
    pub preset_id: String,
    /// How many panes it draws.
    pub pane_count: WireU64,
    /// The focused pane's address.
    pub focused_pane: WireU64,
    /// The context column's share of the canvas.
    pub fraction: f64,
    /// Whether the context column is collapsed to its rail.
    pub collapsed: bool,
    /// Whether the flow pane is folded against the right rail.
    pub flow_collapsed: bool,
    /// Whether the call changed anything. `false` is a real answer: applying
    /// the layout that is already showing is a no-op, not a failure.
    pub changed: bool,
}

/// What a stale caller can do to the canvas.
pub const REARRANGE_STALE: Option<&str> = Some(
    "Rearranging a canvas removes no work: a chart taken off the screen keeps its drawings, its indicators and its bars, and comes back with them. A stale caller can only show the wrong charts, which the result it gets back names.",
);

/// What a stale caller can do to the layout strip.
const TAB_STALE: Option<&str> = Some(
    "Switching, creating or renaming a layout removes no work: every layout keeps its indicators and drawings while another is showing. A stale caller can only show the wrong layout, which the result it gets back names.",
);

pub const APPLY_PRESET: Spec = Spec {
    id: APPLY_PRESET_CAPABILITY_ID,
    module: LAYOUT_MODULE_ID,
    title: "Apply a layout preset",
    description: "Switches the canvas to a named arrangement from the layout registry — the same registry the toolbar picker and the window menu read.",
    permissions: LAYOUT_PERMISSIONS,
    stale_input_safety: REARRANGE_STALE,
    posture: DURABLE,
    pagination: None,
};

pub const MOVE_PANE: Spec = Spec {
    id: MOVE_PANE_CAPABILITY_ID,
    module: LAYOUT_MODULE_ID,
    title: "Move a chart within the stack",
    description: "Moves one context chart up or down the column beside the heatmap. The flow pane does not move: its column is the one thing every preset agrees on.",
    permissions: LAYOUT_PERMISSIONS,
    stale_input_safety: REARRANGE_STALE,
    posture: DURABLE,
    pagination: None,
};

pub const RESIZE: Spec = Spec {
    id: RESIZE_CAPABILITY_ID,
    module: LAYOUT_MODULE_ID,
    title: "Resize the context column",
    description: "Sets the context column's share of the canvas, held inside the same floor a divider drag is held to.",
    permissions: LAYOUT_PERMISSIONS,
    stale_input_safety: REARRANGE_STALE,
    posture: DURABLE,
    pagination: None,
};

pub const COLLAPSE: Spec = Spec {
    id: COLLAPSE_CAPABILITY_ID,
    module: LAYOUT_MODULE_ID,
    title: "Collapse the context column",
    description: "Puts the context charts away, leaving the rail that brings them back. The width they had is kept, so expanding returns the layout the trader chose.",
    permissions: LAYOUT_PERMISSIONS,
    stale_input_safety: REARRANGE_STALE,
    posture: DURABLE,
    pagination: None,
};

pub const EXPAND: Spec = Spec {
    id: EXPAND_CAPABILITY_ID,
    module: LAYOUT_MODULE_ID,
    title: "Expand the context column",
    description: "Brings the context charts back at the width they had before they were collapsed.",
    permissions: LAYOUT_PERMISSIONS,
    stale_input_safety: REARRANGE_STALE,
    posture: DURABLE,
    pagination: None,
};

pub const FLOW_COLLAPSE: Spec = Spec {
    id: FLOW_COLLAPSE_CAPABILITY_ID,
    module: LAYOUT_MODULE_ID,
    title: "Collapse the flow chart",
    description: "Folds the right flow chart to a draggable rail and preserves its width for reopening.",
    permissions: LAYOUT_PERMISSIONS,
    stale_input_safety: REARRANGE_STALE,
    posture: DURABLE,
    pagination: None,
};

pub const FLOW_EXPAND: Spec = Spec {
    id: FLOW_EXPAND_CAPABILITY_ID,
    module: LAYOUT_MODULE_ID,
    title: "Expand the flow chart",
    description: "Restores the right flow chart at its previous width.",
    permissions: LAYOUT_PERMISSIONS,
    stale_input_safety: REARRANGE_STALE,
    posture: DURABLE,
    pagination: None,
};

pub const FOCUS: Spec = Spec {
    id: FOCUS_CAPABILITY_ID,
    module: LAYOUT_MODULE_ID,
    title: "Focus a chart",
    description: "Moves focus to one pane: the chart the status bar speaks for, and the one an indicator or drawing command lands on.",
    permissions: LAYOUT_PERMISSIONS,
    stale_input_safety: REARRANGE_STALE,
    posture: DURABLE,
    pagination: None,
};

pub const INTERVAL: Spec = Spec {
    id: INTERVAL_CAPABILITY_ID,
    module: LAYOUT_MODULE_ID,
    title: "Set a chart's timeframe",
    description: "Sets one context chart's interval, the same value its own header selector writes.",
    permissions: LAYOUT_PERMISSIONS,
    stale_input_safety: REARRANGE_STALE,
    posture: DURABLE,
    pagination: None,
};

pub const BAR_SPEC: Spec = Spec {
    id: BAR_SPEC_CAPABILITY_ID,
    module: LAYOUT_MODULE_ID,
    title: "Set a chart's bar rule",
    description: "Sets one pane's complete alternative-bar rule through the same recut path the toolbar and recording popover use.",
    permissions: LAYOUT_PERMISSIONS,
    stale_input_safety: REARRANGE_STALE,
    posture: DURABLE,
    pagination: None,
};

pub const TAB_SWITCH: Spec = Spec {
    id: TAB_SWITCH_CAPABILITY_ID,
    module: LAYOUT_MODULE_ID,
    title: "Switch layout tab",
    description: "Puts one of the workspace's layouts on one pane — the focused pane of the active tab unless `tab_id`/`pane` name another: its indicators replace what that chart shows, and its drawings stay, being the market's. Panes on other layouts are untouched. The same call the strip's click and Alt+1..9 make.",
    permissions: LAYOUT_PERMISSIONS,
    stale_input_safety: TAB_STALE,
    posture: DURABLE,
    pagination: None,
};

pub const TAB_CREATE: Spec = Spec {
    id: TAB_CREATE_CAPABILITY_ID,
    module: LAYOUT_MODULE_ID,
    title: "Create layout tab",
    description: "Adds an empty layout after the others and puts it on one pane — the focused pane of the active tab, the way the strip's + does. The panes on other layouts are untouched.",
    permissions: LAYOUT_PERMISSIONS,
    stale_input_safety: TAB_STALE,
    posture: DURABLE,
    pagination: None,
};

pub const TAB_RENAME: Spec = Spec {
    id: TAB_RENAME_CAPABILITY_ID,
    module: LAYOUT_MODULE_ID,
    title: "Rename layout tab",
    description: "Renames one layout. Names are unique within the workspace and bounded to what a tab can show.",
    permissions: LAYOUT_PERMISSIONS,
    stale_input_safety: TAB_STALE,
    posture: DURABLE,
    pagination: None,
};

pub const RESIZE_PAIR_CAPABILITY_ID: &str = "layout.pane.resize_pair";

#[derive(Debug, Deserialize, Serialize, JsonSchema)]
pub struct ResizePairInput {
    #[serde(flatten)]
    pub target: TabTarget,
    /// Stable pane IDs from workspace.summary, in upper/lower order.
    pub upper_pane_id: WireU64,
    pub lower_pane_id: WireU64,
    /// Divider position in the whole context column, top=0 and bottom=1.
    /// At most six decimal places. The applied position obeys both neighbor floors.
    pub fraction: quantick_control::wire::CanonicalDecimal,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct ResizePairResult {
    pub tab_id: WireU64,
    pub upper_pane_id: WireU64,
    pub lower_pane_id: WireU64,
    /// Applied divider position, including any floor clamp.
    pub fraction: quantick_control::wire::CanonicalDecimal,
    pub changed: bool,
}

/// The adjacent-charts call as the registry lists it.
pub const RESIZE_PAIR: Spec = Spec {
    id: RESIZE_PAIR_CAPABILITY_ID,
    module: LAYOUT_MODULE_ID,
    title: "Resize adjacent context charts",
    description: "Moves the divider between the named upper and lower context panes. Uses the same neighbor floors as a pointer drag, keeps other boundaries and column width unchanged, and returns the applied position. The current stack must have been drawn.",
    permissions: LAYOUT_PERMISSIONS,
    stale_input_safety: Some(
        "Stable pane IDs must still name adjacent visible charts; otherwise the request is refused before any height changes.",
    ),
    posture: DURABLE,
    pagination: None,
};

/// The scene reports the same splitter's current bounds after an uncertain call.
pub const READBACK: Readback = Readback {
    capability: RESIZE_PAIR_CAPABILITY_ID,
    policy: IdempotencyPolicy::Optional,
    read: SNAPSHOT_CAPABILITY_ID,
    scope: Some(crate::wire::scene::CONTROLS_SCOPE_ID),
    event: None,
    field: "controls[].bounds",
    applied_when: "the addressed context divider's bounds reflect the applied vertical position",
    proven_by: &["every_reachable_optional_row_replays_a_dropped_answer_and_begins_once"],
};

pub const LAYOUT_TEST: &str = "a_dropped_layout_answer_is_replayed_and_the_layout_is_made_once";

/// Version 2 of the layout calls answers through the gateway, exactly.
pub const LAYOUT_V2_TEST: &str = "layout_v2_answers_with_the_exact_share_and_v1_is_still_there";

/// A version-1 answer the wire refuses says the call may have acted.
pub const LAYOUT_V1_REFUSAL_TEST: &str =
    "a_v1_layout_answer_the_wire_refuses_says_the_call_may_have_acted";

pub const LAYOUT_PROOF: &[&str] = &[EVERY_OPTIONAL_TEST, LAYOUT_V2_TEST];

/// Collapse is also the call the v1 refusal test drives.
pub const LAYOUT_COLLAPSE_PROOF: &[&str] =
    &[EVERY_OPTIONAL_TEST, LAYOUT_V2_TEST, LAYOUT_V1_REFUSAL_TEST];

/// The layout-tab calls have one version and are not called by the v2 test.
pub const LAYOUT_TAB_PROOF: &[&str] = &[EVERY_OPTIONAL_TEST];
pub const FLOW_COLLAPSE_PROOF: &[&str] = &[EVERY_OPTIONAL_TEST];

/// `layout.pane.set_bar_spec` has a v2, which the every-optional-row test
/// drives; the v2 test predates it and does not call it.
pub const BAR_SPEC_PROOF: &[&str] = &[EVERY_OPTIONAL_TEST];
/// How a client reconciles an interrupted call that rearranges the cockpit.
///
/// `retry_matrix` joins every family's rows into one table; a row belongs
/// here, beside the capability it reconciles.
pub const READBACKS: &[Readback] = &[
    READBACK,
    snapshot(
        "layout.focus.set",
        Optional,
        workspace::SCOPE_ID,
        "tabs[].panes[].focused",
        "the pane at the address asked for is the focused one, per pane since two context charts share a side; the flag is reported for the active tab only, and a collapsed column reports the flow pane, so reconcile a background or collapsed tab once it is shown",
        LAYOUT_PROOF,
    ),
    snapshot(
        "layout.pane.collapse",
        Optional,
        workspace::SCOPE_ID,
        "tabs[].context_collapsed",
        "the tab's context column reads collapsed",
        LAYOUT_COLLAPSE_PROOF,
    ),
    snapshot(
        "layout.pane.expand",
        Optional,
        workspace::SCOPE_ID,
        "tabs[].context_collapsed",
        "the tab's context column no longer reads collapsed",
        LAYOUT_PROOF,
    ),
    snapshot(
        FLOW_COLLAPSE_CAPABILITY_ID,
        Optional,
        workspace::SCOPE_ID,
        "tabs[].flow_collapsed",
        "the tab's flow pane reads collapsed",
        FLOW_COLLAPSE_PROOF,
    ),
    snapshot(
        FLOW_EXPAND_CAPABILITY_ID,
        Optional,
        workspace::SCOPE_ID,
        "tabs[].flow_collapsed",
        "the tab's flow pane no longer reads collapsed",
        FLOW_COLLAPSE_PROOF,
    ),
    snapshot(
        "layout.pane.move",
        Optional,
        workspace::SCOPE_ID,
        "tabs[].panes[].pane_id",
        "the moved pane's `pane_id` is listed at the address asked for",
        LAYOUT_PROOF,
    ),
    snapshot(
        "layout.pane.resize",
        Optional,
        workspace::SCOPE_ID,
        "tabs[].split_fraction",
        "the tab's split is the share asked for",
        LAYOUT_PROOF,
    ),
    snapshot(
        "layout.pane.set_interval",
        Optional,
        chart::SCOPE_ID,
        "panes[].bar_spec",
        "the pane's bar spec is the interval asked for; it is the spec the bars were built with, which follows a new interval within two frames on the active tab and when a background tab is next shown, so read until it settles",
        LAYOUT_PROOF,
    ),
    snapshot(
        "layout.pane.set_bar_spec",
        Optional,
        chart::SCOPE_ID,
        "panes[].bar_spec",
        "the pane's bar spec is the rule asked for; it is the spec the bars were built with, which follows the call once the pane is re-cut, so read until it settles",
        BAR_SPEC_PROOF,
    ),
    snapshot(
        "layout.preset.apply",
        Optional,
        workspace::SCOPE_ID,
        "tabs[].layout",
        "the tab's layout is the preset asked for",
        LAYOUT_PROOF,
    ),
    snapshot(
        "layout.tab.create",
        Optional,
        workspace::SCOPE_ID,
        "layouts[].name",
        "one more layout than the pre-call reading listed",
        &[LAYOUT_TEST, EVERY_OPTIONAL_TEST, UNKNOWN_OUTCOME_TEST],
    ),
    snapshot(
        "layout.tab.rename",
        Optional,
        workspace::SCOPE_ID,
        "layouts[].name",
        "the layout carries the name asked for",
        LAYOUT_TAB_PROOF,
    ),
    snapshot(
        "layout.tab.switch",
        Optional,
        workspace::SCOPE_ID,
        "tabs[].panes[].layout_id",
        "the pane the call named (the active tab's focused pane unless `tab_id`/`pane` say otherwise) carries the layout asked for",
        LAYOUT_TAB_PROOF,
    ),
];

#[cfg(test)]
mod tests {
    use super::*;
    use quantick_control_host::authority::COCKPIT_LAYOUT_PERMISSION_ID;

    /// Resizing a context pair is a layout call: the cockpit scope alone
    /// does not reach it.
    #[test]
    fn resizing_a_pair_needs_the_layout_scope() {
        assert!(
            RESIZE_PAIR
                .permissions
                .contains(&COCKPIT_LAYOUT_PERMISSION_ID)
        );
    }
}
