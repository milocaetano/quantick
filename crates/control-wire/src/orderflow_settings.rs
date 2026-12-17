//! The order-flow panel by name, on the wire: its calls' ids and inputs, the
//! section a call names, and what each call's readback reads.

use quantick_control::registry::IdempotencyPolicy;
use quantick_control::wire::WireU64;
use quantick_stores::ui_state::PanelSection;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::launch_calls::LaunchCall;
use crate::readback::{EVERY_OPTIONAL_TEST, Readback, snapshot};

pub const OPEN_CAPABILITY_ID: &str = "orderflow.settings.open";
pub const CLOSE_CAPABILITY_ID: &str = "orderflow.settings.close";
pub const SECTION_CAPABILITY_ID: &str = "orderflow.settings.section.set";
pub const LIGHTS_CAPABILITY_ID: &str = "orderflow.settings.lights.set";
/// The panel's state, read off the tab: no paint needed, unlike the scene's controls.
pub const SETTINGS_SCOPE_ID: &str = "orderflow.settings";

/// A section of the panel, as a call names it.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum SettingsSection {
    L2,
    Bubbles,
}

/// A launch's open of the panel on `section`, as the window menu opens it.
#[must_use]
pub fn launch_open(tab_id: u64, section: PanelSection) -> Option<LaunchCall> {
    let input = SettingsOpenInput {
        tab_id: WireU64::new(tab_id),
        section: Some(section.into()),
    };
    Some((OPEN_CAPABILITY_ID, serde_json::to_value(input).ok()?))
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

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SettingsOpenInput {
    pub tab_id: WireU64,
    /// Expand this section and scroll it into view.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub section: Option<SettingsSection>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SettingsCloseInput {
    pub tab_id: WireU64,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SettingsSectionInput {
    pub tab_id: WireU64,
    pub section: SettingsSection,
    pub open: bool,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SettingsLightsInput {
    pub tab_id: WireU64,
    /// On paints the flow pane on the theme's lit surface; off, its dark island.
    pub on: bool,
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
        SECTION_CAPABILITY_ID,
        "tabs[].l2_open",
        "the tab's row reads the value asked for in l2_open or bubbles_open",
    )
    .replays_stateful(),
];
