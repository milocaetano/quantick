//! Validated whole-look application and bounded picker discovery.
use super::BubbleLook;
use crate::StoreError;
use quantick_orderflow::{HeatModel, HeatmapConfig};

pub const PRESET_PAGE_MAX: usize = 64;

impl BubbleLook {
    /// Picker order is preserved; a reload may change it between pages.
    pub fn preset_page(&self, offset: usize, limit: usize) -> Result<Vec<String>, StoreError> {
        if !(1..=PRESET_PAGE_MAX).contains(&limit) {
            return Err(StoreError::invalid(format!(
                "Preset page limit must be 1..={PRESET_PAGE_MAX}"
            )));
        }
        if offset > self.presets.presets.len() {
            return Err(StoreError::invalid(
                "Preset page offset exceeds the available count",
            ));
        }
        Ok(self
            .presets
            .presets
            .iter()
            .skip(offset)
            .take(limit)
            .map(|preset| preset.name.clone())
            .collect())
    }

    /// Uses the UI picker operation, including same-name reapplication, and
    /// the same `spheres` verdict ([`BubbleLook::apply_preset`]). An
    /// identical configuration and selection have no asset or lane effects.
    pub fn apply_named_preset(
        &mut self,
        name: &str,
        config: &mut HeatmapConfig,
        spheres: bool,
    ) -> Result<bool, StoreError> {
        self.apply_named_preset_with(
            name,
            config,
            spheres,
            &quantick_appearance::ResolvedTheme::bundled_dark().orderflow,
        )
    }
    pub fn apply_named_preset_with(
        &mut self,
        name: &str,
        config: &mut HeatmapConfig,
        spheres: bool,
        appearance: &quantick_appearance::orderflow::OrderflowAppearance,
    ) -> Result<bool, StoreError> {
        let preset = match self.presets.get(name) {
            Some(preset) if !name.trim().is_empty() => preset.clone(),
            _ => return Err(StoreError::invalid("Unknown or empty bubble preset name")),
        };
        // Dressed as the pick does, so a look worn without spheres reads as itself.
        let mut desired = config.clone();
        super::dress(&preset, &mut desired, spheres, appearance);
        desired.sanitize();
        if desired == *config && self.look_name == name {
            return Ok(false);
        }
        self.apply_preset_with(name, config, spheres, appearance);
        self.note_edit();
        Ok(true)
    }

    /// The heat's model the bound asset opens on, for the L2 reset.
    #[must_use]
    pub fn factory_heat_model(&self) -> HeatModel {
        let mut config = HeatmapConfig::default();
        if let Some(binding) = &self.asset {
            binding.factory_look(&self.presets).apply_to(&mut config);
        }
        config.heat_model()
    }

    /// The panel's reset: put the bound asset's factory look
    /// ([`AssetBinding::factory_look`]) on `config`; tape-only, the pane's view,
    /// stays. Unbound, the code defaults are restored. Returns whether anything
    /// changed; a screen already on that look is left alone, nothing noted.
    ///
    /// [`AssetBinding::factory_look`]: crate::bubble_asset_store::AssetBinding::factory_look
    pub fn restore_factory(&mut self, config: &mut HeatmapConfig) -> bool {
        let Some(binding) = self.asset.as_ref() else {
            let mut desired = config.clone();
            desired.reset_bubble_visuals();
            desired.sanitize();
            if desired == *config && self.look_name.is_empty() {
                self.status = Some("the bubble defaults are on screen already".to_owned());
                return false;
            }
            *config = desired;
            self.defaults_restored(config);
            return true;
        };
        let look = binding.factory_look(&self.presets);
        let key = binding.key().to_owned();
        let mut desired = config.clone();
        look.apply_to(&mut desired);
        desired.live_lane.tape_only = config.live_lane.tape_only;
        desired.set_heat_model(config.heat_model());
        desired.sanitize();
        let named = if look.name.is_empty() {
            "the default look".to_owned()
        } else {
            format!("'{}'", look.name)
        };
        if desired == *config && self.look_name == look.name {
            self.status = Some(format!("{key} is on its factory look {named} already"));
            return false;
        }
        *config = desired;
        self.look_name.clone_from(&look.name);
        self.name_draft.clone_from(&look.name);
        self.status = Some(format!("factory look {named} restored for {key}"));
        self.note_lane_set(config);
        true
    }
}
