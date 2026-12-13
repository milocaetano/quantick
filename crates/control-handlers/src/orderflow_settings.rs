//! The order-flow panel by name: open it, on a section if one is asked for, close
//! it, and fold or open a section for the asset on screen. The gear, its menu, the
//! key and the headers reach the same state, through the panel's narrow port.

use quantick_control::{
    error::ControlError,
    registry::{IdempotencyPolicy, RegistryError},
    wire::WireU64,
};
use quantick_control_host::actions::ActionRegistry;
use quantick_control_host::authority::{DURABLE, LAYOUT_PERMISSIONS, ORDERFLOW_MODULE_ID, Spec};
use quantick_stores::ui_state::{
    AssetFolds, LIGHTS_DESCRIPTION, LIGHTS_NAME, OrderFlowPanel, PanelControl, PanelSection,
};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::JournalAccess;
use crate::call::{Call, CallCx, CallSpec, dock_call};
use crate::lend::lent_host;
use crate::wire::readback::{EVERY_OPTIONAL_TEST, Readback, snapshot};
use crate::wire::scene::SceneRoleDto;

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
pub fn launch_open(
    tab_id: u64,
    section: PanelSection,
) -> Option<crate::wire::launch_calls::LaunchCall> {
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

/// The panel after a call, whichever one it was.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct SettingsResult {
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
    pub changed: bool,
}

impl SettingsResult {
    /// What `panel` and `folds` say now about `asset`, under a theme that
    /// does or does not offer the lights.
    #[must_use]
    pub fn read(
        tab_id: WireU64,
        asset: &str,
        (panel, lights_offered): (&OrderFlowPanel, bool),
        folds: &AssetFolds,
        changed: bool,
    ) -> Self {
        Self {
            tab_id,
            asset: asset.to_owned(),
            open: panel.is_open(),
            l2_open: folds.section_open(asset, PanelSection::L2),
            bubbles_open: folds.section_open(asset, PanelSection::Bubbles),
            lights_on: panel.lights_on() && lights_offered,
            lights_saved: panel.lights_on(),
            changed,
        }
    }
}

/// Every tab's panel, as it would save.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct SettingsSnapshot {
    pub tabs: Vec<TabSettingsSnapshot>,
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
}

impl TabSettingsSnapshot {
    /// What `panel` and `folds` say now about `asset`, under a theme that
    /// does or does not offer the lights.
    #[must_use]
    pub fn read(
        tab_id: WireU64,
        asset: &str,
        (panel, lights_offered): (&OrderFlowPanel, bool),
        folds: &AssetFolds,
    ) -> Self {
        let read = SettingsResult::read(tab_id, asset, (panel, lights_offered), folds, false);
        Self {
            tab_id: read.tab_id,
            asset: read.asset,
            open: read.open,
            l2_open: read.l2_open,
            bubbles_open: read.bubbles_open,
            lights_on: read.lights_on,
            lights_saved: read.lights_saved,
        }
    }
}

/// One control's row in the scene: its label, role, whether it is selected,
/// why it cannot be operated, the call that operates it, and what its tooltip
/// says where it says more than its label.
pub type SceneRow = (
    &'static str,
    SceneRoleDto,
    bool,
    Option<&'static str>,
    &'static str,
    Option<&'static str>,
);

/// One panel control in the scene, as a [`SceneRow`].
#[must_use]
pub fn scene_row(
    control: PanelControl,
    panel: &OrderFlowPanel,
    folds: &AssetFolds,
    asset: &str,
) -> SceneRow {
    match control {
        PanelControl::Gear => (
            "Order flow settings",
            SceneRoleDto::Toggle,
            panel.is_open(),
            None,
            OPEN_CAPABILITY_ID,
            None,
        ),
        PanelControl::Section(section) => (
            section.title(),
            SceneRoleDto::Toggle,
            folds.section_open(asset, section),
            None,
            SECTION_CAPABILITY_ID,
            None,
        ),
        PanelControl::Close => (
            "Close order flow settings",
            SceneRoleDto::Action,
            false,
            None,
            CLOSE_CAPABILITY_ID,
            None,
        ),
        PanelControl::Lights => (
            LIGHTS_NAME,
            SceneRoleDto::Toggle,
            panel.lights_on(),
            None,
            LIGHTS_CAPABILITY_ID,
            Some(LIGHTS_DESCRIPTION),
        ),
    }
}

/// What a call on one tab's panel works on.
pub struct PanelSeat<'a> {
    pub panel: &'a mut OrderFlowPanel,
    pub folds: &'a mut AssetFolds,
    pub asset: &'a str,
    /// The tab is showing its flow pane, which the panel is attached to.
    pub flow_shown: bool,
    /// The theme authors a lit flow pane, so the bulb is offered.
    pub lights_offered: bool,
}

impl PanelSeat<'_> {
    /// Open the panel, on `section` expanded when one is named: what
    /// `orderflow.settings.open` and the window menu's panel rows do.
    pub fn open(&mut self, section: Option<PanelSection>) -> Result<bool, ControlError> {
        if !self.flow_shown {
            return Err(ControlError::invalid_request(
                "the tab is not showing its flow pane, so it has no order-flow panel to open",
            ));
        }
        // Expanded here and not at the next frame, so the answer is already true.
        let expanded = section.is_some_and(|section| self.folds.set(self.asset, section, true));
        let opened = self.panel.open_on(section);
        Ok(opened || expanded)
    }
}

/// The panel's owner: the tabs it resolves a call's tab id against and the
/// theme that offers the lights.
pub trait OrderflowSettingsOwner {
    /// The seat of the tab `tab` names.
    ///
    /// # Errors
    /// A tab that is not open.
    fn panel_seat(&mut self, tab: u64) -> Result<PanelSeat<'_>, ControlError>;
}

lent_host! {
    /// The window lends its [`OrderflowSettingsOwner`] for one call.
    pub trait OrderflowSettingsHost {
        fn panel_owner(&mut self) -> Box<dyn OrderflowSettingsOwner + '_>;
    }
    impl From;
}

/// Every panel call: the cockpit's layout tier, nothing journaled. A tab
/// saves its panel and the window its asset's folds.
const fn spec(
    id: &'static str,
    title: &'static str,
    description: &'static str,
    stale_input_safety: &'static str,
) -> CallSpec {
    CallSpec::traced(Spec {
        id,
        module: ORDERFLOW_MODULE_ID,
        title,
        description,
        permissions: LAYOUT_PERMISSIONS,
        stale_input_safety: Some(stale_input_safety),
        posture: DURABLE,
        pagination: None,
    })
}

const BY_TAB: &str = "A stable tab ID selects the panel; repeating a call has no further effect, and the result and the orderflow.settings scope report the state.";

impl<H: OrderflowSettingsHost + ?Sized> Call<H> for SettingsOpenInput {
    type Input = Self;
    type Answer = SettingsResult;

    const SPEC: CallSpec = spec(
        OPEN_CAPABILITY_ID,
        "Open the order-flow settings panel",
        "Opens the panel attached to the tab's flow pane, holding the L2 and Bubbles settings. With a section (l2 or bubbles) it also expands that section and scrolls to it. Refused on a tab not showing its flow pane. Presentation only: looking is not enabling, so no layer switches.",
        BY_TAB,
    );

    fn run<A: JournalAccess>(
        input: Self,
        host: &mut H,
        _cx: &mut CallCx<'_, A>,
    ) -> Result<SettingsResult, ControlError> {
        let mut owner = host.panel_owner();
        let mut seat = owner.panel_seat(input.tab_id.get())?;
        let changed = seat.open(input.section.map(PanelSection::from))?;
        Ok(answer(input.tab_id, &seat, changed))
    }
}

impl<H: OrderflowSettingsHost + ?Sized> Call<H> for SettingsCloseInput {
    type Input = Self;
    type Answer = SettingsResult;

    const SPEC: CallSpec = spec(
        CLOSE_CAPABILITY_ID,
        "Close the order-flow settings panel",
        "Closes the panel attached to the tab's flow pane, and the chart takes back its width. Presentation only.",
        BY_TAB,
    );

    fn run<A: JournalAccess>(
        input: Self,
        host: &mut H,
        _cx: &mut CallCx<'_, A>,
    ) -> Result<SettingsResult, ControlError> {
        let mut owner = host.panel_owner();
        let seat = owner.panel_seat(input.tab_id.get())?;
        let closed = seat.panel.close();
        Ok(answer(input.tab_id, &seat, closed))
    }
}

impl<H: OrderflowSettingsHost + ?Sized> Call<H> for SettingsSectionInput {
    type Input = Self;
    type Answer = SettingsResult;

    const SPEC: CallSpec = spec(
        SECTION_CAPABILITY_ID,
        "Fold or open a section of the order-flow settings panel",
        "Folds or opens the L2 or the Bubbles section for the asset the tab shows; every tab on that asset reads the same. Whether or not the panel is open. Presentation only.",
        "A stable tab ID selects the asset; repeating a value has no further effect, and the result and the orderflow.settings scope report it, the panel open or not.",
    );

    fn run<A: JournalAccess>(
        input: Self,
        host: &mut H,
        _cx: &mut CallCx<'_, A>,
    ) -> Result<SettingsResult, ControlError> {
        let mut owner = host.panel_owner();
        let seat = owner.panel_seat(input.tab_id.get())?;
        if !input.open {
            seat.panel.drop_request(input.section.into());
        }
        let changed = seat.folds.set(seat.asset, input.section.into(), input.open);
        Ok(answer(input.tab_id, &seat, changed))
    }
}

impl<H: OrderflowSettingsHost + ?Sized> Call<H> for SettingsLightsInput {
    type Input = Self;
    type Answer = SettingsResult;

    const SPEC: CallSpec = spec(
        LIGHTS_CAPABILITY_ID,
        "Switch the order-flow pane's lights",
        "Sets the bulb beside the order-flow band's gear. On, the flow pane (Trail and Tape) paints on the theme's lit surface: a white plot, liquidity in grey with only the wall in plum, flat rimmed bubbles, and drawings, VWAP and plot inks in the theme's own paper colours. Off, it keeps its dark island. Switching on is refused while the theme authors no lit surface (Dark); off is always taken and clears a choice saved under another theme. lights_on reports what paints now, lights_saved what is kept with the tab and restored on restart. Presentation only: executions, the book and the layers are untouched.",
        "A stable tab ID selects the tab; repeating a value has no further effect, and the result and the orderflow.settings scope report it.",
    );

    fn run<A: JournalAccess>(
        input: Self,
        host: &mut H,
        _cx: &mut CallCx<'_, A>,
    ) -> Result<SettingsResult, ControlError> {
        let mut owner = host.panel_owner();
        let seat = owner.panel_seat(input.tab_id.get())?;
        // Off is always taken: it clears a choice saved under another theme.
        if input.on && !seat.lights_offered {
            return Err(ControlError::invalid_request(
                "the theme authors no lit order-flow surface, so the flow pane has no lights to switch on",
            ));
        }
        let changed = seat.panel.set_lights(input.on);
        Ok(answer(input.tab_id, &seat, changed))
    }
}

fn answer(tab: WireU64, seat: &PanelSeat<'_>, changed: bool) -> SettingsResult {
    let panel = (&*seat.panel, seat.lights_offered);
    SettingsResult::read(tab, seat.asset, panel, seat.folds, changed)
}

pub fn register<H, A>(registry: &mut ActionRegistry<H, A>) -> Result<(), RegistryError>
where
    H: OrderflowSettingsHost + ?Sized,
    A: JournalAccess,
{
    dock_call::<SettingsOpenInput, _, _>(registry)?;
    dock_call::<SettingsCloseInput, _, _>(registry)?;
    dock_call::<SettingsSectionInput, _, _>(registry)?;
    dock_call::<SettingsLightsInput, _, _>(registry)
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

use quantick_operability::{Mapping, Source, UiBehaviour};

/// The doors into this family's calls, joined into the UI behaviour matrix by
/// its manifest row.
pub const BEHAVIOURS: &[UiBehaviour] = &[
    UiBehaviour {
        id: "orderflow.settings.open",
        title: "Open the order-flow panel, on the L2 or the Bubbles section if one is named",
        reach: "the flow pane's gear and its right-click menu; window menu, Panels; a capsule glyph's right-click; Ctrl+Shift+O",
        keys: &[(Source::Hotkey, "ORDERFLOW_SETTINGS_SHORTCUT")],
        mapping: Mapping::Capabilities(&["orderflow.settings.open"]),
    },
    UiBehaviour {
        id: "orderflow.settings.close",
        title: "Close the order-flow panel",
        reach: "the panel's ×; the gear's left click; Ctrl+Shift+O",
        keys: &[(
            Source::Authored,
            "the panel's close button is drawn by the panel, not a pane header entry",
        )],
        mapping: Mapping::Capabilities(&["orderflow.settings.close"]),
    },
    UiBehaviour {
        id: "orderflow.settings.section.set",
        title: "Fold or open a section of the order-flow panel, for the asset on screen",
        reach: "a click on the section's header in the panel",
        keys: &[(
            Source::Authored,
            "the panel's collapsible headers are drawn by the panel, not a pane header entry",
        )],
        mapping: Mapping::Capabilities(&["orderflow.settings.section.set"]),
    },
    UiBehaviour {
        id: "orderflow.settings.lights.set",
        title: "Switch the order-flow pane's lights: white with a plum wall, or the dark island",
        reach: "the light bulb beside the gear on the flow pane's ORDER FLOW band, Light theme only",
        keys: &[(
            Source::Authored,
            "the bulb is drawn by the flow pane's band, beside the gear, not a registry entry",
        )],
        mapping: Mapping::Capabilities(&["orderflow.settings.lights.set"]),
    },
];

#[cfg(test)]
#[path = "orderflow_settings_tests.rs"]
mod orderflow_settings_tests;
