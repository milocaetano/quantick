//! Explicit palette ownership and immutable render snapshots.
use super::{
    HeatmapTheme,
    theme::{OrderflowRenderStyle, Palette, finite_unit, mix_rgb},
};
use crate::HeatRamp as _;
use quantick_appearance::orderflow::OrderflowAppearance;
use quantick_orderbook::BookSide;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(tag = "source", content = "value", rename_all = "snake_case")]
pub enum PaletteChoice {
    #[default]
    Inherited,
    Historical(HeatmapTheme),
    Snapshot(#[serde(deserialize_with = "read_snapshot")] OrderflowAppearance),
}
impl PaletteChoice {
    pub const SELECTABLE: [Self; 4] = [
        Self::Inherited,
        Self::Historical(HeatmapTheme::Bookmap),
        Self::Historical(HeatmapTheme::HighContrast),
        Self::Historical(HeatmapTheme::ColorBlind),
    ];
    pub fn label(self) -> &'static str {
        match self {
            PaletteChoice::Inherited => "Application appearance",
            PaletteChoice::Snapshot(_) => "Saved palette",
            PaletteChoice::Historical(HeatmapTheme::Bookmap) => "Bookmap",
            PaletteChoice::Historical(HeatmapTheme::HighContrast) => "High contrast",
            PaletteChoice::Historical(HeatmapTheme::ColorBlind) => "Color blind",
        }
    }

    pub fn legacy() -> Self {
        Self::Historical(HeatmapTheme::Bookmap)
    }
    pub fn historical(self) -> HeatmapTheme {
        match self {
            Self::Historical(theme) => theme,
            _ => HeatmapTheme::Bookmap,
        }
    }
    /// The choice in force over `inherited`: a palette bound to its surface
    /// (the lit flow pane's) outranks one picked for another ground.
    #[must_use]
    pub fn under(self, inherited: &OrderflowAppearance) -> Self {
        if inherited.surface_bound {
            Self::Inherited
        } else {
            self
        }
    }
    pub fn resolve(self, inherited: &OrderflowAppearance) -> OrderflowAppearance {
        match self.under(inherited) {
            Self::Inherited => *inherited,
            Self::Snapshot(palette) => palette,
            Self::Historical(theme) => {
                let p = Palette::for_theme(theme, |c| c);
                let mut result = *inherited;
                result.crown_backing = p.crown_backing;
                result.separator = p.separator;
                result.preview_grid = p.preview_grid;
                result.preview_path = p.preview_path;
                result.buy = p.buy;
                result.sell = p.sell;
                result.consumption = p.consumption;
                result.depth_only = p.depth_only;
                result.bubble_text = p.bubble_text;
                result.gap_fill = p.gap_fill;
                result.gap_boundary = p.gap_boundary;
                result.lane_now = p.lane_now;
                result.muted_text = p.muted_text;
                result.legend_text = p.legend_text;
                result.legend_background = p.legend_background;
                result.legend_border = p.legend_border;
                // Historical ramps retain their original knots in the renderer.
                result
            }
        }
    }
}
impl OrderflowRenderStyle {
    pub fn resolve_palette(&mut self, choice: PaletteChoice, inherited: &OrderflowAppearance) {
        let choice = choice.under(inherited);
        if inherited.surface_bound {
            self.heat_ramp = None;
        }
        self.theme = choice.historical();
        self.palette = match choice {
            PaletteChoice::Historical(_) => None,
            _ => Some(choice.resolve(inherited)),
        };
    }
    pub fn colors<C>(&self, rgba: impl Fn([u8; 4]) -> C) -> Palette<C> {
        match self.palette {
            Some(p) => Palette {
                crown_backing: rgba(p.crown_backing),
                separator: rgba(p.separator),

                preview_grid: rgba(p.preview_grid),
                preview_path: rgba(p.preview_path),
                buy: rgba(p.buy),
                sell: rgba(p.sell),
                consumption: rgba(p.consumption),
                depth_only: rgba(p.depth_only),
                bubble_text: rgba(p.bubble_text),
                gap_fill: rgba(p.gap_fill),
                gap_boundary: rgba(p.gap_boundary),
                lane_now: rgba(p.lane_now),
                muted_text: rgba(p.muted_text),
                legend_text: rgba(p.legend_text),
                legend_background: rgba(p.legend_background),
                legend_border: rgba(p.legend_border),
                flat_rims: p.flat_rims.map(|rims| rims.map(&rgba)),
            },
            None => Palette::for_theme(self.theme, rgba),
        }
    }
    pub fn thermal_rgb(&self, intensity: f32) -> [u8; 3] {
        if let Some(rgb) = self
            .heat_ramp
            .and_then(|profile| profile.ramp_rgb(intensity))
        {
            return rgb;
        }
        let Some(p) = self.palette else {
            return super::theme::thermal_rgb(self.theme, intensity);
        };
        let t = finite_unit(intensity);
        for i in 1..p.ramp.len() {
            let (from, to) = (p.ramp_stop(i - 1), p.ramp_stop(i));
            if t <= to {
                return mix_rgb(p.ramp[i - 1], p.ramp[i], (t - from) / (to - from));
            }
        }
        p.ramp[8]
    }
    /// Where on the ramp a cell of the look's `intensity` reads: the palette's
    /// own heat gamma over the look's, `(v^look)^palette`; unchanged without one.
    #[must_use]
    pub fn heat_position(&self, intensity: f32) -> f32 {
        let intensity = finite_unit(intensity);
        match self.palette.and_then(|p| p.heat_gamma()) {
            Some(gamma) => intensity.powf(gamma),
            None => intensity,
        }
    }
    /// How much of its ramp colour a cell of the look's `intensity` lays down,
    /// before the look's opacity: full from the palette's fade point up, linear
    /// below it. `None` where the palette authors none: opacity then follows
    /// intensity.
    #[must_use]
    pub fn heat_coverage(&self, intensity: f32) -> Option<f32> {
        let fade = self.palette.and_then(|p| p.heat_fade_below())?;
        Some((finite_unit(intensity) / fade).min(1.0))
    }
    pub fn resting_rgb(&self, side: BookSide, intensity: f32) -> [u8; 3] {
        let tint = match self.palette {
            None => super::theme::resting_tint(self.theme, side),
            Some(p) => {
                let [r, g, b, _] = match side {
                    BookSide::Bid => p.bid_tint,
                    BookSide::Ask => p.ask_tint,
                };
                [r, g, b]
            }
        };
        super::theme::side_tinted(self.thermal_rgb(intensity), tint, intensity)
    }
}
impl PaletteChoice {
    pub fn bubble_rgb(self, inherited: &OrderflowAppearance) -> super::theme::ThemeBubbleRgb {
        let p = self.resolve(inherited);
        let rgb = |[r, g, b, _]: [u8; 4]| [r, g, b];
        super::theme::ThemeBubbleRgb {
            buy: rgb(p.buy),
            sell: rgb(p.sell),
            front: rgb(p.consumption),
            text: rgb(p.bubble_text),
        }
    }
}

fn read_snapshot<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> Result<OrderflowAppearance, D::Error> {
    let palette = OrderflowAppearance::deserialize(deserializer)?;
    palette.validate().map_err(serde::de::Error::custom)?;
    Ok(palette)
}

#[cfg(test)]
#[path = "palette_inline_tests.rs"]
mod palette_inline_tests;

#[cfg(test)]
#[path = "decoration_tests.rs"]
mod decoration_tests;

#[cfg(test)]
#[path = "lit_tests.rs"]
mod lit_tests;
