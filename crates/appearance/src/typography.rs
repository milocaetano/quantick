//! Named text roles. Font families select bundled fonts and retain glyph fallback.

use crate::invariant::Invariant;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

use crate::ThemeError;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum FontFamily {
    Proportional,
    Monospace,
}

#[derive(Debug, Clone, Copy, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct FontSpec {
    pub family: FontFamily,
    pub size: f32,
}

/// The bundled fonts have one weight; text painted again this far right
/// reads bold.
pub const BOLD_STRIKE_PX: f32 = 0.4;

/// Omitted properties inherit that role's Dark setting independently.
#[derive(Debug, Clone, Copy, Default, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct FontOverride {
    pub family: Option<FontFamily>,
    pub size: Option<f32>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(usize)]
pub enum FontRole {
    Heading,
    Body,
    Button,
    Monospace,
    Small,
    ChartAxis,
    ChartLabel,
    Footprint,
    Drawing,
}

impl FontRole {
    pub const ALL: [Self; 9] = [
        Self::Heading,
        Self::Body,
        Self::Button,
        Self::Monospace,
        Self::Small,
        Self::ChartAxis,
        Self::ChartLabel,
        Self::Footprint,
        Self::Drawing,
    ];

    /// Fixed design units for existing painter hierarchies, not theme defaults.
    /// Changing the bundled document must change sizes just like an external file.
    pub const fn reference_size(self) -> f32 {
        match self {
            Self::Heading => 18.0,
            Self::Body | Self::Button => 12.5,
            Self::Monospace | Self::Drawing => 12.0,
            Self::Small => 9.0,
            Self::ChartAxis | Self::ChartLabel => 11.0,
            Self::Footprint => 10.0,
        }
    }

    pub const fn key(self) -> &'static str {
        match self {
            Self::Heading => "heading",
            Self::Body => "body",
            Self::Button => "button",
            Self::Monospace => "monospace",
            Self::Small => "small",
            Self::ChartAxis => "chart_axis",
            Self::ChartLabel => "chart_label",
            Self::Footprint => "footprint",
            Self::Drawing => "drawing",
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Typography([FontSpec; FontRole::ALL.len()]);

impl Default for Typography {
    fn default() -> Self {
        crate::ResolvedTheme::bundled_dark().typography.clone()
    }
}

impl Typography {
    pub fn get(&self, role: FontRole) -> FontSpec {
        self.0[role as usize]
    }

    /// Preserve each painter's established hierarchy while changing its role.
    /// Reference sizes are fixed design units; the configured role remains authoritative.
    pub fn at_size(&self, role: FontRole, reference_size: f32) -> FontSpec {
        FontSpec {
            size: reference_size * self.scale(role),
            ..self.get(role)
        }
    }

    /// Reserve existing chrome geometry for the largest participating text role.
    /// Smaller roles retain historical target sizes; larger roles grow the same
    /// geometry used for painting, hit tests and virtual scrolling.
    pub fn reserve(&self, role: FontRole, reference: f32) -> f32 {
        reference * self.scale(role).max(1.0)
    }
    pub fn layout_scale(&self) -> f32 {
        [FontRole::Body, FontRole::Button, FontRole::Monospace]
            .into_iter()
            .map(|role| self.scale(role))
            .fold(1.0, f32::max)
    }

    pub fn scale(&self, role: FontRole) -> f32 {
        self.get(role).size / role.reference_size()
    }

    pub(crate) fn resolve(
        values: &BTreeMap<String, FontOverride>,
        fallback: Option<&Self>,
    ) -> Result<Self, ThemeError> {
        let mut fonts = Vec::with_capacity(FontRole::ALL.len());
        for role in FontRole::ALL {
            let value = values.get(role.key()).copied().unwrap_or_default();
            let inherited = fallback.map(|fonts| fonts.get(role));
            let required = |property| {
                ThemeError::new(
                    format!("typography.{}.{property}", role.key()),
                    "required in a complete theme",
                )
            };
            fonts.push(FontSpec {
                family: value
                    .family
                    .or(inherited.map(|font| font.family))
                    .ok_or_else(|| required("family"))?,
                size: value
                    .size
                    .or(inherited.map(|font| font.size))
                    .ok_or_else(|| required("size"))?,
            });
        }
        let mut result = Self(fonts.try_into().invariant("one font per role"));
        for (key, value) in values {
            let field = format!("typography.{key}");
            let role = FontRole::ALL
                .into_iter()
                .find(|role| role.key() == key)
                .ok_or_else(|| ThemeError::new(&field, "unknown text role"))?;
            if let Some(size) = value.size
                && (!size.is_finite() || !(6.0..=72.0).contains(&size))
            {
                return Err(ThemeError::new(
                    format!("{field}.size"),
                    "must be finite and between 6 and 72 logical pixels",
                ));
            }
            let font = &mut result.0[role as usize];
            if let Some(family) = value.family {
                font.family = family;
            }
            if let Some(size) = value.size {
                font.size = size;
            }
        }
        Ok(result)
    }
}

/// Glyphs in the widest value label the gutter's column reserves room for.
const VALUE_LABEL_GLYPHS: f32 = 9.0;
/// The shortest price text a gutter is cut for: six glyphs also hold the
/// widest progress line the last-price chip writes, at its smallest size.
const LEAST_PRICE_GLYPHS: usize = 6;
/// A monospace glyph's advance, in em.
const MONO_ADVANCE_EM: f32 = 0.6;
/// What the gutter keeps clear beside a label at reference size: the gap from
/// the axis rule (`quantick_chart`'s `AXIS_LABEL_GAP_PX`, 6) and the price
/// chip's right padding (`TAG_PAD_X_PX`, 3).
const PRICE_LABEL_CLEAR_PX: f32 = 9.0;
/// What a price gutter leaves blank past its widest chip, so the chip never
/// touches the pane's edge: `quantick_chart`'s `TAG_EDGE_PX`.
const PRICE_TAG_EDGE_PX: f32 = 5.0;

/// Text-dependent reservations shared by chart input and painting.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct AxisMetrics {
    pub indicator_header: f32,
    /// The column the axes stand in: what value labels need, until a price
    /// view resolves its own.
    pub gutter: f32,
    pub strip: f32,
    /// The width a theme fixes its price gutters at, over any price text.
    pub fixed_gutter: Option<f32>,
    /// The largest size the price axis writes a price at, and its glyphs'
    /// advance in em.
    pub price_size: f32,
    pub price_advance_em: f32,
    /// What a price gutter keeps clear beside its text.
    pub price_clear: f32,
}
impl Default for AxisMetrics {
    fn default() -> Self {
        Self::new(&Typography::default())
    }
}
impl AxisMetrics {
    /// A theme's fixed reservations over the ones its axis font implies.
    #[must_use]
    pub fn with_axes(self, axes: crate::ChartAxes) -> Self {
        Self {
            fixed_gutter: axes.price_gutter,
            // The chips keep the axis font's size, so a smaller label saves nothing.
            price_size: (self.price_size).max(axes.price_label_size.unwrap_or(0.0)),
            strip: axes.time_strip.unwrap_or(self.strip),
            ..self
        }
    }

    /// The width that fits a price text `glyphs` long and its chip, on a theme
    /// that fixes none.
    #[must_use]
    pub fn price_gutter(&self, glyphs: usize) -> f32 {
        let glyphs = glyphs.max(LEAST_PRICE_GLYPHS) as f32;
        let fitted = glyphs * self.price_size * self.price_advance_em + self.price_clear;
        fitted.min(*crate::AXIS_RESERVATION_RANGE.end())
    }

    pub fn new(typography: &Typography) -> Self {
        let scale = typography.scale(FontRole::ChartAxis);
        let advance_em = match typography.get(FontRole::ChartAxis).family {
            FontFamily::Monospace => MONO_ADVANCE_EM,
            FontFamily::Proportional => 1.0,
        };
        let size = FontRole::ChartAxis.reference_size();
        let label = VALUE_LABEL_GLYPHS * advance_em * size;
        Self {
            indicator_header: 18.0 * scale.max(typography.scale(FontRole::ChartLabel)).max(1.0),
            // The widest label and its chip, flush to the pane's right edge.
            gutter: (label + PRICE_LABEL_CLEAR_PX) * scale,
            strip: 24.0 * scale,
            fixed_gutter: None,
            price_size: size * scale,
            price_advance_em: advance_em,
            // The gap and the padding are painted at one size under any font.
            price_clear: (PRICE_LABEL_CLEAR_PX + PRICE_TAG_EDGE_PX) * scale.max(1.0),
        }
    }
}
