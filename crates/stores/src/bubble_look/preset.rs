//! Validated whole-look application and bounded picker discovery.
use super::BubbleLook;
use crate::StoreError;
use crate::bubble_presets::BubblePreset;
use quantick_orderflow::{HeatModel, HeatmapConfig};

pub const PRESET_PAGE_MAX: usize = 64;

impl BubbleLook {
    /// File order, then the shipped looks the file lacks; a reload may change it between pages.
    pub fn preset_page(&self, offset: usize, limit: usize) -> Result<Vec<String>, StoreError> {
        if !(1..=PRESET_PAGE_MAX).contains(&limit) {
            return Err(StoreError::invalid(format!(
                "Preset page limit must be 1..={PRESET_PAGE_MAX}"
            )));
        }
        if offset > self.presets.looks().count() {
            return Err(StoreError::invalid(
                "Preset page offset exceeds the available count",
            ));
        }
        Ok(self
            .presets
            .looks()
            .skip(offset)
            .take(limit)
            .map(|preset| preset.name.clone())
            .collect())
    }

    /// Uses the UI picker operation, including same-name reapplication
    /// ([`BubbleLook::apply_preset`]). An
    /// identical configuration and selection have no asset or lane effects.
    pub fn apply_named_preset(
        &mut self,
        name: &str,
        config: &mut HeatmapConfig,
    ) -> Result<bool, StoreError> {
        self.apply_named_preset_with(
            name,
            config,
            &quantick_appearance::ResolvedTheme::bundled_dark().orderflow,
        )
    }
    pub fn apply_named_preset_with(
        &mut self,
        name: &str,
        config: &mut HeatmapConfig,
        appearance: &quantick_appearance::orderflow::OrderflowAppearance,
    ) -> Result<bool, StoreError> {
        let preset = match self.presets.get(name) {
            Some(preset) if !name.trim().is_empty() => preset.clone(),
            _ => {
                return Err(StoreError::invalid(format!(
                    "Unknown bubble preset '{name}'; list names with \
                     orderflow.bubbles.presets.list, or reset with orderflow.bubbles.reset"
                )));
            }
        };
        // Dressed as the pick does, so a look worn over another Trail reads as itself.
        let mut desired = config.clone();
        super::dress(&preset, &mut desired, appearance);
        desired.sanitize();
        if desired == *config && self.look_name == preset.name {
            return Ok(false);
        }
        self.apply_preset_with(name, config, appearance);
        Ok(true)
    }

    /// The heat's model the bound asset opens on, for the L2 reset.
    #[must_use]
    pub fn factory_heat_model(&self) -> HeatModel {
        let mut config = HeatmapConfig::default();
        self.factory_look().apply_to(&mut config);
        config.heat_model()
    }

    fn factory_look(&self) -> BubblePreset {
        match &self.asset {
            Some(binding) => binding.factory_look(&self.presets),
            None => super::unbound_look(&self.presets),
        }
    }

    /// The panel's reset: put the bound asset's factory look
    /// ([`AssetBinding::factory_look`]), or the active one unbound, on
    /// `config`; tape-only, the pane's view, stays. Returns whether anything
    /// changed; a screen already on that look is left alone, nothing noted.
    ///
    /// [`AssetBinding::factory_look`]: crate::bubble_asset_store::AssetBinding::factory_look
    pub fn restore_factory(&mut self, config: &mut HeatmapConfig) -> bool {
        let look = self.factory_look();
        let key = (self.asset.as_ref()).map_or("this view", |binding| binding.key());
        let key = key.to_owned();
        let mut desired = config.clone();
        look.apply_to(&mut desired);
        desired.live_lane.tape_only = config.live_lane.tape_only;
        desired.live_lane.shut_by_drag = config.live_lane.shut_by_drag;
        desired.set_heat_model(config.heat_model());
        desired.sanitize();
        if desired == *config && self.look_name == look.name {
            self.status = Some(format!(
                "{key} is on its factory look '{}' already",
                look.name
            ));
            return false;
        }
        *config = desired;
        self.look_name.clone_from(&look.name);
        self.name_draft.clone_from(&look.name);
        self.status = Some(format!("factory look '{}' restored for {key}", look.name));
        self.note_lane_set(config);
        true
    }
}
