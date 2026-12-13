//! Per-plot style the trader set, layered over what the indicator declared.
//!
//! An indicator declares its plots — colour, width, shape — in its
//! [`IndicatorDescriptor`](quantick_indicators::IndicatorDescriptor); the trader's
//! changes are a sparse layer over it (`None` wherever they said nothing) that
//! survives every rebuild and is never written back into the author's numbers.

use quantick_appearance::ResolvedTheme;
use quantick_indicators::{PlotSpec, Rgba8};

/// Thinnest a plot may be dragged to and still be a line rather than a rumour.
pub const MIN_PLOT_WIDTH_PX: f32 = 0.5;
/// Thickest, past which a line stops reading as a series and starts reading as
/// a band — and hides the candles it is drawn over.
pub const MAX_PLOT_WIDTH_PX: f32 = 8.0;

/// What the trader changed about one plot. Every field `None` means "whatever
/// the indicator declared" — the state a plot nobody touched is always in.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct PlotOverride {
    /// Draw this plot at all. Distinct from the legend's eye, which hides the
    /// whole indicator: this hides one series of several.
    pub visible: Option<bool>,
    /// Line/marker colour.
    pub color: Option<Rgba8>,
    /// Stroke width in pixels, clamped to [`MIN_PLOT_WIDTH_PX`]..=[`MAX_PLOT_WIDTH_PX`].
    pub width: Option<f32>,
}

impl PlotOverride {
    /// Nothing was changed about this plot.
    pub fn is_default(self) -> bool {
        self.visible.is_none() && self.color.is_none() && self.width.is_none()
    }
}

/// The style one plot actually draws with this frame: the declaration with the
/// trader's layer applied. Resolved rather than stored, so a rebuilt indicator's
/// declared colours still show wherever the trader did not override.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ResolvedPlot {
    pub visible: bool,
    pub color: Rgba8,
    pub width: f32,
}

/// One indicator's style layer, indexed by plot position.
///
/// Sparse and grown on demand: an unstyled indicator allocates nothing.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct StyleOverride {
    plots: Vec<PlotOverride>,
}

impl StyleOverride {
    /// Build from a saved layer, in plot order.
    pub fn from_plots(plots: Vec<PlotOverride>) -> Self {
        let mut style = Self { plots };
        style.trim();
        style
    }

    /// What the trader set for plot `index` — the empty override when they set
    /// nothing, which is every plot until they open the dialog.
    pub fn get(&self, index: usize) -> PlotOverride {
        self.plots.get(index).copied().unwrap_or_default()
    }

    /// Record an override for plot `index`, growing the layer if needed.
    pub fn set(&mut self, index: usize, over: PlotOverride) {
        if index >= self.plots.len() {
            if over.is_default() {
                return;
            }
            self.plots.resize(index + 1, PlotOverride::default());
        }
        self.plots[index] = over;
        self.trim();
    }

    /// Hand every plot back to what the indicator declared.
    pub fn clear(&mut self) {
        self.plots.clear();
    }

    /// Nothing here overrides anything.
    pub fn is_default(&self) -> bool {
        self.plots.iter().all(|plot| plot.is_default())
    }

    /// The layer as stored, for persistence.
    pub fn plots(&self) -> &[PlotOverride] {
        &self.plots
    }

    /// The style plot `index` draws with, given what its spec declared and
    /// the ink its surface's theme gives it ([`theme_ink`]): the trader's
    /// colour wins, then the theme's, then the declaration.
    pub fn resolve(&self, index: usize, spec: &PlotSpec, ink: Option<Rgba8>) -> ResolvedPlot {
        let over = self.get(index);
        ResolvedPlot {
            visible: over.visible.unwrap_or(true),
            color: over.color.or(ink).unwrap_or(spec.base_color),
            width: over.width.map_or(spec.width, |px| {
                px.clamp(MIN_PLOT_WIDTH_PX, MAX_PLOT_WIDTH_PX)
            }),
        }
    }

    /// Drop trailing empty entries so a layer reset by hand serialises as
    /// absent rather than as a row of nulls.
    fn trim(&mut self) {
        while self.plots.last().is_some_and(|plot| plot.is_default()) {
            self.plots.pop();
        }
    }
}

/// The ink `theme` gives plot `plot` of the indicator titled `indicator`, if
/// any. Theme plot inks are opaque, so the premultiplied bytes are straight.
pub fn theme_ink(theme: &ResolvedTheme, indicator: &str, plot: &str) -> Option<Rgba8> {
    let [r, g, b, a] = theme.plot_ink(indicator, plot)?.to_array();
    Some(Rgba8::new(r, g, b, a))
}

#[cfg(test)]
#[path = "indicator_style_tests.rs"]
mod indicator_style_tests;
