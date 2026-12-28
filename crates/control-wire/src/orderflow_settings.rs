//! The order-flow panel by name, on the wire: its calls' ids, inputs, answer
//! and specs, the section a call names, and what each call's readback reads.

use quantick_control::registry::IdempotencyPolicy;
use quantick_control::wire::WireU64;
use quantick_control_host::authority::{DURABLE, LAYOUT_PERMISSIONS, ORDERFLOW_MODULE_ID};
use quantick_stores::ui_state::PanelSection;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::command::CommandId;
use crate::readback::{EVERY_OPTIONAL_TEST, Readback, snapshot};

/// The panel's state, read off the tab: no paint needed, unlike the scene's controls.
pub const SETTINGS_SCOPE_ID: &str = "orderflow.settings";

const BY_TAB: &str = "A stable tab ID selects the panel; repeating a call has no further effect, and the result and the orderflow.settings scope report the state.";

/// A section of the panel, as a call names it.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum SettingsSection {
    L2,
    Bubbles,
}

/// `orderflow.settings.open` by name, with the input it decodes.
pub const OPEN_COMMAND: CommandId<SettingsOpenInput> = CommandId::new(OPEN_CAPABILITY_ID);

/// The open of `tab_id`'s panel on `section`, as the window menu and a launch
/// send it.
#[must_use]
pub fn open_section(tab_id: u64, section: PanelSection) -> crate::command::Invoke {
    let input = SettingsOpenInput {
        tab_id: WireU64::new(tab_id),
        section: Some(section.into()),
    };
    crate::command::Invoke::new(OPEN_COMMAND, &input)
}

/// `orderflow.settings.close` by name, with the input it decodes.
pub const CLOSE_COMMAND: CommandId<SettingsCloseInput> = CommandId::new(CLOSE_CAPABILITY_ID);

/// The gear's click and the panel's key on `tab_id`, as the trader's hand:
/// close the panel when it is `open`, open it as it was left when not.
#[must_use]
pub fn toggle_by_hand(tab_id: u64, open: bool) -> crate::command::Invoke {
    let tab_id = WireU64::new(tab_id);
    if open {
        return crate::command::Invoke::new(CLOSE_COMMAND, &SettingsCloseInput { tab_id });
    }
    let input = SettingsOpenInput {
        tab_id,
        section: None,
    };
    crate::command::Invoke::new(OPEN_COMMAND, &input)
}

impl From<PanelSection> for SettingsSection {
    fn from(section: PanelSection) -> Self {
        match section {
            PanelSection::L2 => Self::L2,
            PanelSection::Bubbles => Self::Bubbles,
        }
    }
}

impl From<SettingsSection> for PanelSection {
    fn from(section: SettingsSection) -> Self {
        match section {
            SettingsSection::L2 => Self::L2,
            SettingsSection::Bubbles => Self::Bubbles,
        }
    }
}

/// One tab's panel and its asset's folds, whether or not anything painted them.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct TabSettingsSnapshot {
    pub tab_id: WireU64,
    /// The asset whose sections these are.
    pub asset: String,
    pub open: bool,
    pub l2_open: bool,
    pub bubbles_open: bool,
    /// The flow pane paints lit now: the lights are saved on and the theme
    /// authors a lit surface (Light).
    #[serde(default)]
    pub lights_on: bool,
    /// The lights as saved with the tab, whatever the theme paints.
    #[serde(default)]
    pub lights_saved: bool,
    /// The help popup, what each mark means, is open; hiding the flow pane
    /// closes it.
    #[serde(default)]
    pub help_open: bool,
}

crate::define_capability! {
    call;
    pub const OPEN_CAPABILITY_ID: &str = "orderflow.settings.open";
    input:
    #[derive(Eq)]
    struct SettingsOpenInput {
        pub tab_id: WireU64,
        /// Expand this section and scroll it into view.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pub section: Option<SettingsSection>,
    },
    result:
    /// The panel after a call, whichever one it was.
    #[derive(Eq)]
    struct SettingsResult {
        #[serde(flatten)]
        pub panel: TabSettingsSnapshot,
        pub changed: bool,
    },
    spec: OPEN = {
        module: ORDERFLOW_MODULE_ID,
        title: "Open the order-flow settings panel",
        description: "Opens the panel attached to the tab's flow pane, holding the L2 and Bubbles settings. With a section (l2 or bubbles) it also expands that section and scrolls to it. Refused on a tab not showing its flow pane. Presentation only: looking is not enabling, so no layer switches.",
        permissions: LAYOUT_PERMISSIONS,
        stale_input_safety: Some(BY_TAB),
        posture: DURABLE,
    },
}

crate::define_capability! {
    call;
    pub const CLOSE_CAPABILITY_ID: &str = "orderflow.settings.close";
    input:
    #[derive(Eq)]
    struct SettingsCloseInput {
        pub tab_id: WireU64,
    },
    spec: CLOSE = {
        module: ORDERFLOW_MODULE_ID,
        title: "Close the order-flow settings panel",
        description: "Closes the panel attached to the tab's flow pane, and the chart takes back its width. Presentation only.",
        permissions: LAYOUT_PERMISSIONS,
        stale_input_safety: Some(BY_TAB),
        posture: DURABLE,
    },
}

crate::define_capability! {
    call;
    pub const SECTION_CAPABILITY_ID: &str = "orderflow.settings.section.set";
    input:
    #[derive(Eq)]
    struct SettingsSectionInput {
        pub tab_id: WireU64,
        pub section: SettingsSection,
        pub open: bool,
    },
    spec: SECTION = {
        module: ORDERFLOW_MODULE_ID,
        title: "Fold or open a section of the order-flow settings panel",
        description: "Folds or opens the L2 or the Bubbles section for the asset the tab shows; every tab on that asset reads the same. Whether or not the panel is open. Presentation only.",
        permissions: LAYOUT_PERMISSIONS,
        stale_input_safety: Some(
            "A stable tab ID selects the asset; repeating a value has no further effect, and the result and the orderflow.settings scope report it, the panel open or not.",
        ),
        posture: DURABLE,
    },
}

crate::define_capability! {
    call;
    pub const LIGHTS_CAPABILITY_ID: &str = "orderflow.settings.lights.set";
    input:
    #[derive(Eq)]
    struct SettingsLightsInput {
        pub tab_id: WireU64,
        /// On paints the flow pane on the theme's lit surface; off, its dark island.
        pub on: bool,
    },
    spec: LIGHTS = {
        module: ORDERFLOW_MODULE_ID,
        title: "Switch the order-flow pane's lights",
        description: "Sets the ground the order-flow settings page's colour rows choose, On dark or On white. On, the flow pane (Trail and Tape) paints on the theme's lit surface: a white plot, liquidity in its chosen colours' ramp for white, darker as size grows, flat rimmed bubbles, and drawings, VWAP and plot inks in the theme's own paper colours. Off, it keeps its dark island. Switching on is refused while the theme authors no lit surface (Dark); off is always taken and clears a choice saved under another theme. lights_on reports what paints now, lights_saved what is kept with the tab and restored on restart. Presentation only: executions, the book and the layers are untouched.",
        permissions: LAYOUT_PERMISSIONS,
        stale_input_safety: Some(
            "A stable tab ID selects the tab; repeating a value has no further effect, and the result and the orderflow.settings scope report it.",
        ),
        posture: DURABLE,
    },
}

crate::define_capability! {
    call;
    pub const HELP_CAPABILITY_ID: &str = "orderflow.settings.help.set";
    input:
    #[derive(Eq)]
    struct SettingsHelpInput {
        pub tab_id: WireU64,
        /// On opens the popup; off closes it.
        pub on: bool,
    },
    spec: HELP = {
        module: ORDERFLOW_MODULE_ID,
        title: "Open or close the order-flow help",
        description: "Opens or closes the popup under the order-flow title row's ? key: each mark of the book (L2) and of the trades with its picture, its name and one sentence, the marks switched off dimmed. Opening is refused on a tab not showing its flow pane; closing is always taken. Presentation only: no layer switches and the chart does not move.",
        permissions: LAYOUT_PERMISSIONS,
        stale_input_safety: Some(BY_TAB),
        posture: DURABLE,
    },
}

const fn readback(
    capability: &'static str,
    field: &'static str,
    applied_when: &'static str,
) -> Readback {
    snapshot(
        capability,
        IdempotencyPolicy::Optional,
        SETTINGS_SCOPE_ID,
        field,
        applied_when,
        &[EVERY_OPTIONAL_TEST],
    )
}

pub const READBACKS: &[Readback] = &[
    readback(
        OPEN_CAPABILITY_ID,
        "tabs[].open",
        "the tab's row reads open, and the section asked for reads open too",
    )
    .replays_stateful(),
    readback(
        CLOSE_CAPABILITY_ID,
        "tabs[].open",
        "the tab's row no longer reads open",
    )
    .replays_stateful(),
    readback(
        LIGHTS_CAPABILITY_ID,
        "tabs[].lights_on",
        "the tab's row reads the value asked for",
    )
    .replays_stateful(),
    readback(
        HELP_CAPABILITY_ID,
        "tabs[].help_open",
        "the tab's row reads the value asked for",
    )
    .replays_stateful(),
    readback(
        SECTION_CAPABILITY_ID,
        "tabs[].l2_open",
        "the tab's row reads the value asked for in l2_open or bubbles_open",
    )
    .replays_stateful(),
];
