//! Native reference indicators: hand-written Rust implementations of the
//! [`Indicator`] contract, and the performance reference for scripts.
//!
//! Each lives in its own file and is registered here with one `pub use` and
//! one [`NATIVES`] entry; the application iterates the catalog and never names
//! a native. Natives clone kernels for the preview push, so committed state
//! never advances inside a forming bar.

mod avwap;
mod cvd;
mod ema;
#[cfg(feature = "fake-native")]
mod fake;
mod volume;

pub use avwap::{AVWAP_BAND_PAIRS, AVWAP_PLOT_COUNT, AnchoredVwap};
pub use cvd::Cvd;
pub use ema::Ema;
#[cfg(feature = "fake-native")]
pub use fake::Fake;
pub use volume::{VOLUME_SOURCE_NOTE, Volume};

use crate::indicator::Indicator;
use crate::input::{InputSpec, InputValue};
use crate::output::Rgba8;

/// One native indicator as everything above this crate sees it: a stable id,
/// the exact menu label and a constructor at declared defaults. The docking
/// port: the application iterates [`NATIVES`] and looks entries up by
/// [`Native::id`], never naming a particular native.
pub struct Native {
    /// Stable identity, serialised into the workspace and reported by the
    /// control plane. Never change one: a saved workspace names it.
    pub id: &'static str,
    /// The menu entry a chart toolbar prints, verbatim.
    pub menu_label: &'static str,
    construct: fn() -> Box<dyn Indicator>,
    /// Independent bottom band height, or the ordinary price/pane scale.
    pub bottom_scale_fraction: Option<f32>,
    /// Whether the output measures source volume and needs its units labelled.
    pub measures_volume: bool,
}

impl Native {
    /// Provenance caveat shared by chart legends and control catalog readers.
    #[must_use]
    pub fn source_note(&self) -> Option<&'static str> {
        self.measures_volume.then_some(VOLUME_SOURCE_NOTE)
    }

    /// A fresh instance at its declared defaults.
    #[must_use]
    pub fn build(&self) -> Box<dyn Indicator> {
        (self.construct)()
    }

    /// An instance with saved values bound through [`Indicator::rebind`],
    /// falling back to the declared defaults for anything they do not cover.
    #[must_use]
    pub fn build_with(&self, values: &[InputValue]) -> Box<dyn Indicator> {
        let base = self.build();
        match base.rebind(values) {
            Some(bound) => bound,
            None => base,
        }
    }

    /// The inputs a fresh instance declares, in binding order.
    #[must_use]
    pub fn default_inputs(&self) -> Vec<InputSpec> {
        self.build().descriptor().inputs.to_vec()
    }
}

/// Every native this build ships, in menu order. New entries are
/// **appended**, never inserted: this order is the chart's indicator menu.
pub static NATIVES: &[Native] = &[
    Native {
        id: "native.ema",
        menu_label: "Add EMA(9) on close",
        construct: || Box::new(Ema::default()),
        bottom_scale_fraction: None,
        measures_volume: false,
    },
    Native {
        id: "native.cvd",
        menu_label: "Add CVD pane",
        construct: || Box::new(Cvd::new()),
        bottom_scale_fraction: None,
        measures_volume: false,
    },
    Native {
        id: "native.volume",
        menu_label: "Add Volume",
        construct: || Box::new(Volume::default()),
        bottom_scale_fraction: Some(0.25),
        measures_volume: true,
    },
    // Feature-gated test native, never in a build a trader runs (`fake.rs`).
    #[cfg(feature = "fake-native")]
    Native {
        id: "native.fake",
        menu_label: "Add FAKE(2)",
        construct: || Box::new(Fake::default()),
        bottom_scale_fraction: None,
        measures_volume: false,
    },
];

/// The native with this id, or `None` for an id no build ships (newer build,
/// withdrawn native). Callers report it and never substitute another.
#[must_use]
pub fn native(id: &str) -> Option<&'static Native> {
    NATIVES.iter().find(|native| native.id == id)
}

/// Stroke width of a native's plot, in points (`PlotSpec::width`'s unit).
pub(crate) const PLOT_WIDTH_PT: f32 = 1.5;

pub(crate) const EMA_COLOR: Rgba8 = Rgba8::opaque(255, 179, 0);

/// Length a fresh EMA declares in its input spec.
pub(crate) const EMA_DEFAULT_LEN: i64 = 9;

pub(crate) const CVD_COLOR: Rgba8 = Rgba8::opaque(41, 182, 246);

/// Anchored VWAP center line color: the chart drawing tool's reserved cyan
/// (`theme::DRAW_CYAN`), so one feature shows in one color.
pub(crate) const AVWAP_COLOR: Rgba8 = Rgba8::opaque(77, 208, 225);

/// Band line colors, pair 1..=3: same hue, fading with distance from vwap.
pub(crate) const AVWAP_LINE_COLORS: [Rgba8; 3] = [
    Rgba8::new(77, 208, 225, 150),
    Rgba8::new(77, 208, 225, 110),
    Rgba8::new(77, 208, 225, 80),
];

/// Translucent fills between each band pair; alphas chosen to stay legible
/// when all three stack over candles.
pub(crate) const AVWAP_FILL_COLORS: [Rgba8; 3] = [
    Rgba8::new(77, 208, 225, 20),
    Rgba8::new(77, 208, 225, 13),
    Rgba8::new(77, 208, 225, 8),
];

/// Default σ multipliers a fresh Anchored VWAP declares for its three bands;
/// the chart's drawing tool seeds its own defaults from these.
pub const AVWAP_BAND_MULTS: [f64; 3] = [1.0, 2.0, 3.0];

#[cfg(test)]
mod mod_tests;
