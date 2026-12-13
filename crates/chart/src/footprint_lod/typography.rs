//! Shared text budgets for footprint level selection and painting.
use super::{GLYPH_EM, LADDER_MIN_FONT_PX, QUANTITY_GLYPHS, RowFloors};
use quantick_appearance::{FontFamily, FontRole, Typography};

#[derive(Debug, Clone, Copy)]
pub struct FootprintText {
    scale: f32,
    glyph_em: f32,
}
impl FootprintText {
    pub fn new(typography: &Typography) -> Self {
        Self {
            scale: typography.scale(FontRole::Footprint),
            // A conservative budget when the configured family has variable digits.
            glyph_em: match typography.get(FontRole::Footprint).family {
                FontFamily::Monospace => GLYPH_EM,
                FontFamily::Proportional => 1.0,
            },
        }
    }
    pub fn width_scale(self) -> f32 {
        self.scale * self.glyph_em / GLYPH_EM
    }
    pub fn row_floors(self, mut floors: RowFloors) -> RowFloors {
        floors.compact *= self.scale;
        floors.detailed *= self.scale;
        floors
    }
    /// Fit the font within both dimensions, with the same legibility floor as LOD.
    pub fn fitted_size(self, row_height: f32, width: f32) -> f32 {
        (row_height - 2.0)
            .min(width / (QUANTITY_GLYPHS * self.glyph_em))
            .clamp(LADDER_MIN_FONT_PX * self.scale, 13.0 * self.scale)
    }
    /// [`Self::fitted_size`] in the reference units the scene painter scales by
    /// the role's configured size, so it lands on that fit.
    pub fn reference_size(self, row_height: f32, width: f32) -> f32 {
        self.fitted_size(row_height, width) / self.scale
    }
}

#[cfg(test)]
#[path = "typography_tests.rs"]
mod typography_tests;
