//! What a tool is handed when it paints or hit-tests.

use smallvec::SmallVec;

use crate::chart::PriceScale;
use crate::{ChartPoint, DrawingPayload, DrawingStyle, Px, TextMetrics};

/// The screen-space grab points of one selected object. Six covers every tool
/// (the channel is widest), so the handle pass allocates nothing per frame.
pub type Handles = SmallVec<[Px; 6]>;

/// The price-axis heights one drawing asks to be tagged at, in screen `y`.
/// Sized inline so the pass over every visible object allocates nothing.
pub type AxisLevels = SmallVec<[f32; 2]>;

/// What an anchor's second coordinate means in the band being painted. A tool
/// that reads a number back must ask: `pts` and `%` are price words, and a
/// percent over a signed cumulative series is false.
#[derive(Clone, Copy)]
pub enum ValueUnit<'a> {
    /// The instrument's price.
    Price,
    /// An indicator's own value, named by that pane's label.
    Indicator(&'a str),
}

/// Everything a tool may need beyond screen anchors when painting or
/// hit-testing: payload, chart-space anchors and the price scale.
#[derive(Clone, Copy)]
pub struct DrawContext<'a> {
    /// Ambient decoration only; authored style and payload stay independent.
    pub appearance: &'a quantick_appearance::ResolvedTheme,
    pub payload: &'a dyn DrawingPayload,
    pub anchors: &'a [ChartPoint],
    pub scale: &'a PriceScale,
    /// Screen pixels per bar slot, for tools that paint a *series*. `<= 0`: the
    /// pane could not say, and such a tool draws nothing.
    pub px_per_bar: f32,
    /// What `scale` measures on this band.
    pub unit: ValueUnit<'a>,
    /// Whether this is the first band painting an object that crosses all of
    /// them: readout plates and handles paint only there.
    pub primary_band: bool,
    /// The object's own style; hit-testing reads it too (invisible fill: no hit).
    pub style: DrawingStyle,
    pub selected: bool,
    /// True during the selection halo pass: tools draw only stroke geometry.
    pub halo: bool,
    /// True while this object's *content* is edited elsewhere on screen (the
    /// on-chart note editor): a tool whose content is words paints none of it.
    pub content_editing: bool,
    /// How big a label sets, asked of the renderer that owns the fonts.
    pub text: &'a dyn TextMetrics,
}

impl DrawContext<'_> {
    /// Both axes' scales where this object is painted, for a note's size.
    #[must_use]
    pub fn text_spacing(&self) -> crate::TextSpacing {
        crate::TextSpacing::at(self.px_per_bar, Some(self.scale))
    }
}

#[cfg(any(test, feature = "test-support"))]
impl<'a> DrawContext<'a> {
    /// The context a tool test starts from: dark theme, price band, 20 px per
    /// bar, default style, unselected, unmeasured text. Tests override fields
    /// with `..DrawContext::base(..)`.
    #[must_use]
    pub fn base(
        payload: &'a dyn DrawingPayload,
        anchors: &'a [ChartPoint],
        scale: &'a PriceScale,
    ) -> Self {
        Self {
            appearance: quantick_appearance::ResolvedTheme::bundled_dark(),
            payload,
            anchors,
            scale,
            px_per_bar: 20.0,
            unit: ValueUnit::Price,
            primary_band: true,
            style: DrawingStyle::default(),
            selected: false,
            halo: false,
            content_editing: false,
            text: &crate::UNMEASURED,
        }
    }
}
