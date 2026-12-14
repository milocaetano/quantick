//! Select the chart's sphere calibration without replacing the tape look.
use super::BubbleLook;
use crate::StoreError;
use crate::config::AssetMode;
use quantick_orderflow::{TickBubbleStyle, TickTuning};

impl BubbleLook {
    #[must_use]
    pub fn asset_mode(&self) -> Option<&AssetMode> {
        self.asset().and_then(|asset| asset.mode())
    }

    #[must_use]
    pub fn quantity_unit(&self) -> Option<&str> {
        self.asset().and_then(|asset| asset.quantity_unit())
    }

    /// Every preset carrying tick spheres; none unless the asset's mode is on.
    #[must_use]
    pub fn tick_presets(&self) -> Vec<String> {
        if self.asset_mode().is_none() {
            return Vec::new();
        }
        self.presets()
            .presets
            .iter()
            .filter(|preset| preset.tick_bubbles.is_some())
            .map(|preset| preset.name.clone())
            .collect()
    }

    /// The spheres `preset` names. `None` (drop spheres) is always allowed; a
    /// named preset must be one this asset offers.
    pub fn tick_style(&self, preset: Option<&str>) -> Result<Option<TickBubbleStyle>, StoreError> {
        let Some(name) = preset else {
            return Ok(None);
        };
        if self.asset_mode().is_none() {
            return Err(StoreError::invalid(
                "Tick sphere presets require an asset whose config asset mode is on",
            ));
        }
        if !self.tick_presets().iter().any(|choice| choice == name) {
            return Err(StoreError::invalid(format!(
                "Unknown tick sphere preset: {name}"
            )));
        }
        Ok(self
            .presets()
            .get(name)
            .and_then(|preset| preset.tick_bubbles))
    }

    /// The spheres `preset` names with `tuning` applied; a field `tuning`
    /// leaves out keeps `worn`'s value when `worn` is that preset already,
    /// else the preset's own.
    pub fn tick_style_tuned(
        &self,
        preset: Option<&str>,
        tuning: TickTuning,
        worn: Option<TickBubbleStyle>,
    ) -> Result<Option<TickBubbleStyle>, StoreError> {
        let same = preset.is_some() && self.tick_preset_worn(worn).as_deref() == preset;
        let tuning = tuning.or_worn(worn.filter(|_| same));
        Ok(self.tick_style(preset)?.map(|style| tuning.apply(style)))
    }

    /// A saved look from before peak spheres (`peak_spheres` absent) that
    /// otherwise wears a preset takes that preset's peak switch;
    /// a look that says `false` keeps it.
    pub fn adopt_preset_peaks(&self, config: &mut quantick_orderflow::HeatmapConfig) {
        let Some(tick) = &mut config.volume_dots.tick_bubbles else {
            return;
        };
        if tick.peak_spheres.is_some() {
            return;
        }
        let bare = |style: TickBubbleStyle| TickBubbleStyle {
            peak_spheres: None,
            ..style
        };
        let preset = self
            .presets()
            .presets
            .iter()
            .filter_map(|preset| preset.tick_bubbles)
            .find(|style| bare(*style) == bare(*tick));
        if let Some(preset) = preset {
            tick.peak_spheres = preset.peak_spheres;
        }
    }

    /// The offered sphere preset `current` is, if it is one. A pane's own
    /// tuning of a preset (peak spheres, opacity) still wears that preset.
    #[must_use]
    pub fn tick_preset_worn(&self, current: Option<TickBubbleStyle>) -> Option<String> {
        let tuned = |style: Option<TickBubbleStyle>| {
            style.map(|style| match current {
                Some(current) => TickTuning::worn(current).apply(style),
                None => style,
            })
        };
        self.tick_presets()
            .into_iter()
            .find(|name| self.tick_style(Some(name)).ok().map(tuned) == Some(current))
    }

    /// The line under the sphere picker, naming the unit only when the mode does.
    #[must_use]
    pub fn tick_hint(&self) -> String {
        match self.quantity_unit() {
            Some(unit) => {
                format!("Tick chart spheres · quantity in {unit} · tape settings stay as selected")
            }
            None => "Tick chart spheres · tape settings stay as selected".to_owned(),
        }
    }
}

#[cfg(test)]
#[path = "tick_tests.rs"]
mod tick_tests;
