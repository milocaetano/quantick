//! The look over the workspace's tabs: `appearance.apply` stores the theme and
//! publishes it, and the chart style's calls reach the settings window, the
//! layer switches and the panes' menu rows, with the chart settings window's
//! state the window lends beside the runtime. The one painted thing they
//! reach, the window's own theme, is the window's [`ThemeChrome`].

use quantick_appearance::Appearance;
use quantick_chart_interaction::pane::MenuIntent;
use quantick_control::error::ControlError;
use quantick_control_handlers::appearance::AppearancePort;
use quantick_control_handlers::chart_settings::ChartStyleOwner;
use quantick_control_handlers::drawing_autosave;
use quantick_control_handlers::pane_menu::NO_OWNER;
use quantick_control_wire::chart_settings::{ChartSettingsInput, ChartSettingsResult};
use quantick_drawings::presets::PresetStore;
use quantick_orderflow::ConfigDoor;
use quantick_session::tab_shell::TabShell;
use quantick_stores::appearance::AppearanceStore;
use quantick_stores::candle_presets::PresetError;

use super::WorkspaceOwners;
use crate::chart_settings::pane_surface;
use crate::layer_wiring::LayerWiring;
use crate::layout_adapter::LayoutChrome;
use crate::workspace_runtime::WorkspaceRuntime;

/// What the appearance owner needs of the window's painted chrome.
pub trait ThemeChrome {
    /// Install `appearance` on the window's own painting, its palette and
    /// typography, before the chart owners follow it.
    fn publish_theme(&mut self, appearance: &Appearance);
}

/// Publish the stored appearance to every owner that paints with it, after
/// the window's own theme: the drawing defaults, the shared chart style and
/// each pane's candles and drawings, which resolve on the canvas this frame
/// paints.
pub fn sync_appearance<S: TabShell + 'static>(
    runtime: &mut WorkspaceRuntime<S>,
    presets: &mut PresetStore,
) {
    presets.sync_theme(&runtime.appearance);
    if runtime
        .chart_theme
        .sync(&mut runtime.style, &runtime.appearance)
    {
        runtime.style_revision = runtime.style_revision.saturating_add(1);
    }
    let theme = runtime.appearance.resolved();
    for pane in runtime.tabs.iter_mut().flat_map(|tab| tab.panes_mut()) {
        let surface = pane_surface::<S>(pane);
        let candles = &mut pane.presentation.candles;
        candles.follow_theme(theme, surface);
        let canvas = candles.canvas(&runtime.style, theme, surface);
        pane.drawings.follow_ground(&*presets, canvas);
    }
}

/// `appearance.apply` stores the theme and publishes it to every painter.
impl<S: TabShell + 'static, C: ThemeChrome> AppearancePort for WorkspaceOwners<'_, S, C> {
    fn appearance_store(&self) -> &AppearanceStore {
        &self.runtime.appearance
    }
    fn appearance_store_mut(&mut self) -> &mut AppearanceStore {
        &mut self.runtime.appearance
    }
    fn publish_appearance(&mut self) {
        self.chrome.publish_theme(&self.runtime.appearance);
        sync_appearance(self.runtime, self.presets);
    }
}

impl<S: TabShell + 'static, C> WorkspaceOwners<'_, S, C>
where
    S::Flow: ConfigDoor,
{
    /// The chart-layer owner over the workspace and the chart settings window.
    pub(super) fn layer_wiring(&mut self) -> LayerWiring<'_, S> {
        LayerWiring::of(self.runtime, self.chart_settings)
    }
}

/// The chart look's calls: the settings window, the layer switches and the
/// panes' menu rows, on the tabs the workspace holds.
impl<S: TabShell + 'static, C: LayoutChrome<S>> ChartStyleOwner for WorkspaceOwners<'_, S, C>
where
    S::Flow: ConfigDoor,
{
    fn drawing_autosave(
        &mut self,
        tab: u64,
        pane: u64,
        on: Option<bool>,
    ) -> Result<(bool, bool), ControlError> {
        self.runtime.require_pane(tab, pane)?;
        (self.layout().drawing_autosave(tab, pane, on))
            .map_err(|error| drawing_autosave::unavailable(error.to_string()))
    }
    fn apply_chart_settings(
        &mut self,
        input: ChartSettingsInput,
    ) -> Result<ChartSettingsResult, PresetError> {
        self.layer_wiring().settings_host().chart_settings(input)
    }
    fn switch_chart_layer(&mut self, tab_id: u64, pane_id: u64, layer_id: &str, visible: bool) {
        if let Some((index, side, layer)) =
            self.runtime.resolve_chart_layer(tab_id, pane_id, layer_id)
        {
            self.layer_wiring().set_visible(index, side, layer, visible);
        }
    }
    fn invoke_pane_menu(
        &mut self,
        tab: u64,
        pane: u64,
        choice: MenuIntent,
    ) -> Result<(), ControlError> {
        let (index, missed) = self
            .runtime
            .invoke_pane_menu(self.presets, tab, pane, choice)?;
        self.layer_wiring().apply_actions(Some(index));
        (!missed)
            .then_some(())
            .ok_or_else(|| ControlError::invalid_request(NO_OWNER))
    }
}
