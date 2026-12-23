//! The settings panel's door: one lending call, [`OrderflowPane::edit_panel`],
//! hands the panel's controls the config, the look and the capture bucket,
//! and commits whatever they changed as one setting. The look's whole-pane
//! calls (factory reset, tick spheres) are here too.
use quantick_backpressure::worker::WorkerThreads;
use quantick_orderflow::book_worker::commit::CaptureGrouping;
use quantick_orderflow::engine::BookPublished;
use quantick_orderflow::{HeatmapConfig, TickTuning};
use quantick_stores::StoreError;
use quantick_stores::bubble_look::{BubbleLook, LoadedPresets};

use super::OrderflowPane;

/// What the panel's controls write during one draw, lent by
/// [`OrderflowPane::edit_panel`].
pub struct PanelEdit<'a> {
    pub config: &'a mut HeatmapConfig,
    pub look: &'a mut BubbleLook,
    /// The capture bucket, whose draft the bucket control edits.
    pub capture_grouping: &'a mut CaptureGrouping,
    pub published: &'a BookPublished,
    /// The preview's lights, as the panel switches them.
    pub lights_on: bool,
    /// The flow pane's opening rule an asset worn here carries.
    worn_ignore_opening: Option<bool>,
}

impl PanelEdit<'_> {
    /// Take the presets file `loaded` again ([`BubbleLook::reload`]), wearing
    /// the asset's look when the reload moves it.
    pub fn reload_presets(&mut self, loaded: LoadedPresets) {
        if let Some(worn) = self.look.reload(loaded, self.config) {
            self.look
                .wear(&worn.settings, worn.keep_navigation, self.config);
            self.worn_ignore_opening = Some(worn.settings.flow_ignore_opening);
        }
    }

    /// The L2 tab's reset: the depth map as the asset opens on it.
    pub fn reset_l2_visuals(&mut self) {
        self.config.reset_l2_visuals();
        self.config.set_heat_model(self.look.factory_heat_model());
        self.capture_grouping.follow(self.config.price_grouping);
    }

    /// Wear the tick-sphere preset `name`, or regional FLOW for `None`; a
    /// refused pick changes nothing.
    pub fn wear_tick(&mut self, name: Option<&str>) {
        let worn = self.config.volume_dots.tick_bubbles;
        if let Ok(style) = self
            .look
            .tick_style_tuned(name, TickTuning::default(), worn)
        {
            self.config.volume_dots.tick_bubbles = style;
        }
    }
}

impl<T: WorkerThreads> OrderflowPane<T> {
    /// Lend the panel's controls what they write, then commit the change as
    /// one setting. Answers whether capture must restart because the base
    /// capture resolution changed.
    pub fn edit_panel(&mut self, edit: impl FnOnce(&mut PanelEdit<'_>)) -> bool {
        self.sync_published();
        let before = self.config.clone();
        let mut panel = PanelEdit {
            config: &mut self.config,
            look: &mut self.look,
            capture_grouping: &mut self.capture_grouping,
            published: &self.published,
            lights_on: self.settings_panel.lights_on(),
            worn_ignore_opening: None,
        };
        edit(&mut panel);
        if let Some(ignore) = panel.worn_ignore_opening {
            self.flow_execution.set_ignore_opening(ignore);
        }
        self.commit_config_changes(before)
    }

    /// The panel's reset as one call ([`BubbleLook::restore_factory`]):
    /// whether the look on screen moved.
    pub fn reset_bubble_look(&mut self) -> bool {
        let before = self.config.clone();
        let changed = self.look.restore_factory(&mut self.config);
        if changed {
            self.commit_config_changes(before);
        }
        changed
    }

    /// Wear the tick-sphere preset `name` tuned by `tuning`.
    ///
    /// # Errors
    ///
    /// The look's refusal when `name` or `tuning` cannot be worn.
    pub fn apply_tick_preset(
        &mut self,
        name: Option<&str>,
        tuning: TickTuning,
    ) -> Result<bool, StoreError> {
        let worn = self.config.volume_dots.tick_bubbles;
        let style = self.look.tick_style_tuned(name, tuning, worn)?;
        Ok(self.edit_config(|config| config.volume_dots.tick_bubbles = style))
    }
}

/// The panel's controls and buttons, for tests that drive it without
/// drawing it: each door is the operation the control itself calls.
#[cfg(any(test, feature = "test-support"))]
impl<T: WorkerThreads> OrderflowPane<T> {
    /// A panel control's change, through the door the panel's draw takes.
    pub fn edit_config_for_test(&mut self, edit: impl FnOnce(&mut HeatmapConfig)) {
        let before = self.config.clone();
        edit(&mut self.config);
        self.commit_config_changes(before);
    }

    /// Type `name` into the preset name field.
    pub fn set_preset_name_draft_for_test(&mut self, name: &str) {
        name.clone_into(self.look.name_draft_mut());
    }

    /// "save", with the presets file written by `writer`.
    pub fn press_save_preset_for_test(
        &mut self,
        writer: impl FnOnce(
            &quantick_stores::bubble_presets::BubblePresetFile,
        ) -> Result<std::path::PathBuf, quantick_stores::StoreError>,
    ) {
        self.look.save_preset(&self.config, writer);
    }

    /// "delete", with the presets file written by `writer`.
    pub fn press_delete_preset_for_test(
        &mut self,
        writer: impl FnOnce(
            &quantick_stores::bubble_presets::BubblePresetFile,
        ) -> Result<std::path::PathBuf, quantick_stores::StoreError>,
    ) {
        self.look.delete_preset(writer);
    }

    /// The reload button, over the presets file read from `path`.
    pub fn press_reload_presets_for_test(&mut self, path: std::path::PathBuf) {
        let loaded = quantick_stores::bubble_presets::load_from(Some(path));
        self.reload_presets_from(loaded);
    }

    /// "reset bubble visuals", through the door the control call takes.
    pub fn press_reset_bubble_visuals_for_test(&mut self) {
        self.reset_bubble_look();
    }

    /// Move `switch` as its toolbar or menu does.
    pub fn switch_layer(&mut self, switch: quantick_layers::OrderflowSwitch, on: bool) {
        use quantick_chart::orderflow_layers::write_switch;
        self.edit_config(|config| write_switch(config, switch, on));
    }
}
