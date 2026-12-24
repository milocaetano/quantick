//! The order-flow panel by name: open it, on a section if one is asked for, close
//! it, and fold or open a section for the asset on screen. The gear, its menu, the
//! key and the headers reach the same state, through the panel's narrow port.

use quantick_control::{error::ControlError, registry::RegistryError, wire::WireU64};
use quantick_control_host::actions::ActionRegistry;
use quantick_stores::ui_state::{
    AssetFolds, LIGHTS_DESCRIPTION, LIGHTS_NAME, OrderFlowPanel, PanelControl, PanelSection,
};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::JournalAccess;
use crate::call::{Call, CallCx, CallSpec, dock_call};
use crate::lend::{Family, Lend};
use quantick_control_wire::orderflow_settings::{
    CLOSE, CLOSE_CAPABILITY_ID, LIGHTS, LIGHTS_CAPABILITY_ID, OPEN, OPEN_CAPABILITY_ID, SECTION,
    SECTION_CAPABILITY_ID, SettingsCloseInput, SettingsLightsInput, SettingsOpenInput,
    SettingsResult, SettingsSectionInput,
};
use quantick_control_wire::scene::{SceneRoleDto, SceneRow};

/// What `panel` and `folds` say now about `asset`, under a theme that does
/// or does not offer the lights.
#[must_use]
pub fn read(
    tab_id: WireU64,
    asset: &str,
    (panel, lights_offered): (&OrderFlowPanel, bool),
    folds: &AssetFolds,
    changed: bool,
) -> SettingsResult {
    SettingsResult {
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
        let read = read(tab_id, asset, (panel, lights_offered), folds, false);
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
    /// The theme authors a lit flow pane, so the white ground is offered.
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

/// The order-flow panel's family: every call borrows the window's
/// [`OrderflowSettingsOwner`].
pub struct OrderflowSettings;

impl Family for OrderflowSettings {
    type Lent<'a> = Box<dyn OrderflowSettingsOwner + 'a>;
}

/// Lent calls that are themselves the owner convert as they are.
impl<'a, T: OrderflowSettingsOwner + 'a> From<T> for Box<dyn OrderflowSettingsOwner + 'a> {
    fn from(owner: T) -> Self {
        Box::new(owner)
    }
}

// Every panel call: the cockpit's layout tier, nothing journaled. A tab
// saves its panel and the window its asset's folds.
impl<H: Lend<OrderflowSettings> + ?Sized> Call<H> for SettingsOpenInput {
    type Input = Self;
    type Answer = SettingsResult;

    const SPEC: CallSpec = CallSpec::traced(OPEN);

    fn run<A: JournalAccess>(
        input: Self,
        host: &mut H,
        _cx: &mut CallCx<'_, A>,
    ) -> Result<SettingsResult, ControlError> {
        let mut owner = host.lend();
        let mut seat = owner.panel_seat(input.tab_id.get())?;
        let changed = seat.open(input.section.map(PanelSection::from))?;
        Ok(answer(input.tab_id, &seat, changed))
    }
}

impl<H: Lend<OrderflowSettings> + ?Sized> Call<H> for SettingsCloseInput {
    type Input = Self;
    type Answer = SettingsResult;

    const SPEC: CallSpec = CallSpec::traced(CLOSE);

    fn run<A: JournalAccess>(
        input: Self,
        host: &mut H,
        _cx: &mut CallCx<'_, A>,
    ) -> Result<SettingsResult, ControlError> {
        let mut owner = host.lend();
        let seat = owner.panel_seat(input.tab_id.get())?;
        let closed = seat.panel.close();
        Ok(answer(input.tab_id, &seat, closed))
    }
}

impl<H: Lend<OrderflowSettings> + ?Sized> Call<H> for SettingsSectionInput {
    type Input = Self;
    type Answer = SettingsResult;

    const SPEC: CallSpec = CallSpec::traced(SECTION);

    fn run<A: JournalAccess>(
        input: Self,
        host: &mut H,
        _cx: &mut CallCx<'_, A>,
    ) -> Result<SettingsResult, ControlError> {
        let mut owner = host.lend();
        let seat = owner.panel_seat(input.tab_id.get())?;
        if !input.open {
            seat.panel.drop_request(input.section.into());
        }
        let changed = seat.folds.set(seat.asset, input.section.into(), input.open);
        Ok(answer(input.tab_id, &seat, changed))
    }
}

impl<H: Lend<OrderflowSettings> + ?Sized> Call<H> for SettingsLightsInput {
    type Input = Self;
    type Answer = SettingsResult;

    const SPEC: CallSpec = CallSpec::traced(LIGHTS);

    fn run<A: JournalAccess>(
        input: Self,
        host: &mut H,
        _cx: &mut CallCx<'_, A>,
    ) -> Result<SettingsResult, ControlError> {
        let mut owner = host.lend();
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
    read(tab, seat.asset, panel, seat.folds, changed)
}

pub fn register<H, A>(registry: &mut ActionRegistry<H, A>) -> Result<(), RegistryError>
where
    H: Lend<OrderflowSettings> + ?Sized,
    A: JournalAccess,
{
    dock_call::<SettingsOpenInput, _, _>(registry)?;
    dock_call::<SettingsCloseInput, _, _>(registry)?;
    dock_call::<SettingsSectionInput, _, _>(registry)?;
    dock_call::<SettingsLightsInput, _, _>(registry)
}

use quantick_operability::{Mapping, Source, UiBehaviour};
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
        reach: "the lamp right of the gear on the flow pane's ORDER FLOW band; Order flow settings, the lamp and the On dark and On white colour rows; Light theme only",
        keys: &[(
            Source::Authored,
            "the colour rows are drawn by the order-flow settings page, not a registry entry",
        )],
        mapping: Mapping::Capabilities(&["orderflow.settings.lights.set"]),
    },
];

#[cfg(test)]
#[path = "orderflow_settings_tests.rs"]
mod orderflow_settings_tests;
