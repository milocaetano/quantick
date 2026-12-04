//! The order-flow settings surface: the L2 dock tab, the bubbles dock tab,
//! the live-lane and bubble control groups they are built from, and the
//! bubble preset picker with its save and reload.
//!
//! Drawn only while a dock tab is open, never on the chart's own frame.
//! Every control writes the same `HeatmapConfig` field the chart reads, and
//! the root's `commit_config_changes` is the one door a change goes
//! through to reach the worker.

use eframe::egui;
use egui_phosphor::regular as icons;
use quantick_control_handlers::bubble_pane::TickSpherePane;
use rust_decimal::prelude::ToPrimitive as _;

use crate::bubble_presets;
use crate::panel_chrome;
use crate::ui_state::PanelSection;

use super::OrderflowView;
use quantick_orderflow::status_appearance::status_token;

mod bubble_sections;
mod l2_sections;
mod preview;
#[cfg(test)]
#[path = "settings/tests/tape_only_controls.rs"]
mod tape_only_controls;

use bubble_sections::{
    BubbleHealthSection, ClusteringSection, ColoursSection, ConsumptionMarksSection, LabelsSection,
    LiveLaneSection, SizePlacementSection,
};
use l2_sections::{
    BookHealthSection, LiquidityRangesSection, LiquidityResponseSection, ScaleHistorySection,
    VisualLayersSection,
};
use preview::draw_preview;

impl OrderflowView {
    /// Picker, save and reload for the named bubble looks.
    ///
    /// Every change is kept for the asset on screen; saving names the look
    /// as a preset any asset can pick, never over a look other assets open on.
    fn draw_bubble_presets(&mut self, ui: &mut egui::Ui, spheres: bool) {
        // The picker reads the stored presets while the closure below wants to
        // mutate them, so it hands back an index and the name is read after.
        // Cloning every name each frame would be the other way out, and this
        // runs on the render thread.
        let mut chosen = None;
        ui.horizontal(|ui| {
            ui.label("preset");
            let selected = if self.look.look_name().is_empty() {
                "— custom —"
            } else {
                self.look.look_name()
            };
            egui::ComboBox::from_id_salt("bubble_preset")
                .selected_text(selected)
                .show_ui(ui, |ui| {
                    for (index, preset) in self.look.presets().presets.iter().enumerate() {
                        if ui
                            .selectable_label(self.look.look_name() == preset.name, &preset.name)
                            .clicked()
                        {
                            chosen = Some(index);
                        }
                    }
                });
            if ui
                .small_button(icons::ARROW_CLOCKWISE)
                .on_hover_text("reload the presets file from disk; an asset with settings of its own keeps them")
                .clicked()
            {
                self.reload_presets_from(bubble_presets::load());
            }
        });
        ui.horizontal(|ui| {
            let hint = crate::theme::supporting_text(ui, "preset name");
            crate::theme::preset_input(ui,
                egui::TextEdit::singleline(self.look.name_draft_mut())
                    .hint_text(hint)
                    .desired_width(150.0),
            );
            if ui
                .button("save")
                .on_hover_text("write the current bubble settings to the presets file as a preset any asset can pick")
                .clicked()
            {
                self.look.save_preset_with(&self.config, &crate::theme::get(ui.ctx()).resolved.orderflow, bubble_presets::save);
            }
            if ui
                .add_enabled(self.look.draft_is_stored(), egui::Button::new("delete"))
                .on_hover_text("remove this preset from the file")
                .clicked()
            {
                self.look.delete_preset(bubble_presets::save);
            }
        });
        if let Some(index) = chosen
            && let Some(name) = self
                .look
                .presets()
                .presets
                .get(index)
                .map(|preset| preset.name.clone())
        {
            self.look.apply_preset_with(
                &name,
                &mut self.config,
                spheres,
                &crate::theme::get(ui.ctx()).resolved.orderflow,
            );
        }
        ui.small(format!("presets · {}", self.look.source()));
        self.draw_asset_save(ui);
    }

    fn draw_asset_save(&mut self, ui: &mut egui::Ui) {
        let mut save_switched = None;
        if let Some(asset) = self.look.asset() {
            let mut save = asset.saves_changes();
            if ui
                .checkbox(&mut save, "Save changes for this asset")
                .on_hover_text(format!(
                    "On: a change here is saved for {key} alone and shown in every tab on {key}. \
                     Off: a change stays on this tab for this session only — not saved, not shown \
                     in other tabs; another market and back, or a restart, brings back what is \
                     saved. Back on, what this tab shows is saved for {key} — unless another tab \
                     or an import changed what is saved meanwhile: then this tab shows that.",
                    key = asset.key()
                ))
                .changed()
            {
                save_switched = Some(save);
            }
            let saved = asset
                .unsaved()
                .map_or_else(String::new, |why| format!(" — not saved: {why}"));
            crate::theme::supporting_label(
                ui,
                format!(
                    "settings kept for asset {} only ({}){saved}",
                    asset.key(),
                    asset.source().as_str()
                ),
            );
        }
        if let Some(on) = save_switched {
            self.look.set_save_changes(on);
        }
        if let Some(status) = self.look.status() {
            ui.small(status.to_owned());
        }
    }

    /// A section header's state: the status line's first words, or the look.
    pub(crate) fn panel_section_state(&self, section: PanelSection) -> String {
        match section {
            PanelSection::L2 => quantick_chart::pane_header::book_headline(&self.published.status),
            PanelSection::Bubbles => self.look.look_name().to_owned(),
        }
    }

    /// The panel's L2 body: everything the depth map owns. Returns
    /// whether capture must restart because the base capture resolution
    /// changed.
    ///
    /// The layer's *toggle* lives in the toolbar; this body is settings only —
    /// opening it never starts capture (looking is not enabling).
    pub fn draw_l2_tab(&mut self, ui: &mut egui::Ui) -> bool {
        let palette = crate::theme::get(ui.ctx());
        self.sync_published();
        let before = self.config.clone();
        ui.label(
            egui::RichText::new(self.published.status.label())
                .small()
                .color(*palette.get(status_token(&self.published.status))),
        );
        ui.small("Brightness is resting liquidity. Green/red bubbles are confirmed trades.");
        ui.small(
            "A bite means a compatible L2 reduction; a violet tail is an unattributed withdrawal.",
        );
        draw_preview(ui, &self.config, self.settings_panel.lights_on()).on_hover_text(
                    "Deterministic preview: persistent wall, aligned depletion, full withdrawal and clustered trades.",
                );

        LiquidityRangesSection {
            config: &mut self.config,
        }
        .show(ui);
        VisualLayersSection {
            config: &mut self.config,
        }
        .show(ui);
        LiquidityResponseSection {
            config: &mut self.config,
        }
        .show(ui);
        ScaleHistorySection {
            config: &mut self.config,
            capture_grouping_draft: &mut self.capture_grouping_draft,
        }
        .show(ui);
        panel_chrome::block_footer(ui, |ui| {
            BookHealthSection {
                published: &self.published,
            }
            .show(ui);
            if ui.button("reset L2 visuals").clicked() {
                self.config.reset_l2_visuals();
                self.capture_grouping_draft = self
                    .config
                    .price_grouping
                    .to_f64()
                    .unwrap_or(self.capture_grouping_draft);
            }
        });
        self.commit_config_changes(before)
    }

    /// The panel's Bubbles body: the aggression layer's settings.
    /// Everything here is independent of L2 capture — bubbles are built from
    /// the aggregate-trade stream. Same return contract as
    /// [`Self::draw_l2_tab`].
    pub fn draw_bubbles_tab(&mut self, ui: &mut egui::Ui, tick_chart: bool) -> bool {
        self.sync_published();
        let before = self.config.clone();
        ui.small(
                    "Confirmed executions from the trade stream. Colour is the aggressor side; area is quantity.",
                );
        ui.small("This layer is independent: it keeps drawing with L2 capture off.");
        draw_preview(ui, &self.config, self.settings_panel.lights_on()).on_hover_text(
                    "Deterministic preview: every control below shows its effect here, without waiting for a trade.",
                );
        panel_chrome::caption(ui, "preset");
        let rule = TickSpherePane::new(tick_chart, self.look.asset_mode().is_some());
        self.draw_bubble_presets(ui, rule.may_choose());
        self.draw_tick_bubbles(ui, rule);
        panel_chrome::caption(ui, "clustering");

        ui.checkbox(&mut self.config.show_aggressions, "show aggression bubbles")
            .on_hover_text(
                "records and projects confirmed trades; does not start or stop L2 depth capture. \
                         The chart layer switch (Ctrl+B), one of this asset's bubble settings",
            );
        ui.add_enabled_ui(self.config.show_aggressions, |ui| {
            self.draw_bubble_controls(ui);
        });

        panel_chrome::block_footer(ui, |ui| {
            BubbleHealthSection {
                health: &self.published.health,
                show_aggressions: self.config.show_aggressions,
            }
            .show(ui);
            if ui
                .button("reset bubble visuals")
                .on_hover_text(
                    "restores this asset's factory look; saved for the asset like any change here; \
                     L2 and history settings stay as they are",
                )
                .clicked()
            {
                // Committed with the rest of the panel's changes below.
                self.look.restore_factory(&mut self.config);
            }
        });
        self.commit_config_changes(before)
    }

    /// Every visual choice for the bubbles, in the order the tab shows them:
    /// how prints fold, the live lane, then the bubbles themselves — size and
    /// placement, the marks a consuming print leaves, labels, and colour.
    fn draw_bubble_controls(&mut self, ui: &mut egui::Ui) {
        let theme_rgb = self
            .config
            .palette
            .bubble_rgb(&crate::theme::get(ui.ctx()).resolved.orderflow);
        let config = &mut self.config;
        ClusteringSection {
            config: &mut *config,
        }
        .show(ui);
        // Read after the clustering section drew: a history window picked
        // this frame is the one the live lane's "Same as history" inherits.
        let lane_set = LiveLaneSection {
            window_setting: self.look.lane_window_setting(),
            inherited_cluster_ms: config.bubble_cluster_ms,
            volume_dots: config.volume_dots.enabled,
            native_block: super::layers::native_tape_block(config),
            bbo_block: super::layers::bbo_lines_block(config),
            lane: &mut config.live_lane,
        }
        .show(ui);
        let native_tape = config.native_tape() && config.volume_dots.enabled;
        let fixed_tape_size = native_tape
            && config.live_lane.stable_size
            && !config.volume_dots.auto_full
            && config.bubbles.size_reference == quantick_orderflow::BubbleSizeReference::Fixed;
        let bubbles = &mut config.bubbles;
        SizePlacementSection {
            bubbles: &mut *bubbles,
            native_tape,
            fixed_tape_size,
        }
        .show(ui);
        ConsumptionMarksSection {
            bubbles: &mut *bubbles,
        }
        .show(ui);
        LabelsSection {
            bubbles: &mut *bubbles,
        }
        .show(ui);
        ColoursSection { bubbles, theme_rgb }.show(ui);
        if lane_set {
            self.look.note_lane_set(&self.config);
        }
    }

    /// The panel's reset as one call
    /// ([`quantick_stores::bubble_look::BubbleLook::restore_factory`]):
    /// whether the look on screen moved.
    pub(crate) fn reset_bubble_look(&mut self) -> bool {
        let before = self.config.clone();
        let changed = self.look.restore_factory(&mut self.config);
        if changed {
            self.commit_config_changes(before);
        }
        changed
    }

    pub(crate) fn apply_tick_preset(
        &mut self,
        name: Option<&str>,
        tuning: quantick_orderflow::TickTuning,
    ) -> Result<bool, String> {
        let worn = self.config.volume_dots.tick_bubbles;
        let style = self.look.tick_style_tuned(name, tuning, worn)?;
        Ok(self.edit_config(|config| config.volume_dots.tick_bubbles = style))
    }

    /// A chart-only preset picker, beside the whole-look preset controls.
    fn draw_tick_bubbles(&mut self, ui: &mut egui::Ui, rule: TickSpherePane) {
        let current = self.config.volume_dots.tick_bubbles;
        let Some(choices) = rule.offered(self.look.tick_presets(), current.is_some()) else {
            return;
        };
        let selected = self.look.tick_preset_worn(current);
        let label = selected.as_deref().unwrap_or(if current.is_some() {
            "Custom spheres"
        } else {
            "Regional FLOW"
        });
        egui::ComboBox::from_id_salt("tick_sphere_preset")
            .selected_text(label)
            .show_ui(ui, |ui| {
                if ui
                    .selectable_label(current.is_none(), "Regional FLOW")
                    .clicked()
                {
                    let _ = self.apply_tick_preset(None, Default::default());
                }
                for name in &choices {
                    if ui
                        .selectable_label(selected.as_ref() == Some(name), name)
                        .clicked()
                    {
                        let _ = self.apply_tick_preset(Some(name), Default::default());
                    }
                }
            });
        let tune = rule.tune(selected.as_deref());
        if let Some(style) = &mut self.config.volume_dots.tick_bubbles {
            ui.add_enabled_ui(tune.is_ok(), |ui| {
                let mut peaks = style.peaks();
                let hint = "one sphere per peak of each zoom region's volume by price; \
                            sized by rank among the spheres on screen, vivid when one-sided";
                if ui
                    .checkbox(&mut peaks, "Peak spheres")
                    .on_hover_text(hint)
                    .changed()
                {
                    style.peak_spheres = Some(peaks);
                }
                let range = quantick_orderflow::config::controls::OPACITY_RANGE;
                ui.add(egui::Slider::new(&mut style.opacity, range).text("sphere opacity"));
            });
            if let Err(refusal) = tune {
                ui.small(refusal.reason());
            }
        }
        ui.small(self.look.tick_hint());
    }
}

/// The panel's controls and buttons, for tests that drive it without
/// drawing it: each door is the operation the control itself calls.
#[cfg(test)]
impl OrderflowView {
    /// A panel control's change, through the door the panel's draw takes.
    pub(crate) fn edit_config_for_test(
        &mut self,
        edit: impl FnOnce(&mut quantick_orderflow::HeatmapConfig),
    ) {
        let before = self.config.clone();
        edit(&mut self.config);
        self.commit_config_changes(before);
    }

    /// Type `name` into the preset name field.
    pub(crate) fn set_preset_name_draft_for_test(&mut self, name: &str) {
        name.clone_into(self.look.name_draft_mut());
    }

    /// "save", with the presets file written by `writer`.
    pub(crate) fn press_save_preset_for_test(
        &mut self,
        writer: impl FnOnce(&bubble_presets::BubblePresetFile) -> Result<std::path::PathBuf, String>,
    ) {
        self.look.save_preset(&self.config, writer);
    }

    /// "delete", with the presets file written by `writer`.
    pub(crate) fn press_delete_preset_for_test(
        &mut self,
        writer: impl FnOnce(&bubble_presets::BubblePresetFile) -> Result<std::path::PathBuf, String>,
    ) {
        self.look.delete_preset(writer);
    }

    /// The reload button, over the presets file read from `path`.
    pub(crate) fn press_reload_presets_for_test(&mut self, path: std::path::PathBuf) {
        self.reload_presets_from(bubble_presets::load_from(Some(path)));
    }

    /// "reset bubble visuals", through the door the control call takes.
    pub(crate) fn press_reset_bubble_visuals_for_test(&mut self) {
        self.reset_bubble_look();
    }
}
