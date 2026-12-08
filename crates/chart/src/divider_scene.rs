//! The provenance marks across a candle pane as paint lists: the dashed seam
//! where venue candles give way to bars built from prints, the solid rule
//! where backfilled prints give way to live ones, and a dashed mark at every
//! feed gap.
//!
//! Every position, colour and string is decided here; the window's scene
//! painter only blits the list. Each colour is resolved from the theme the
//! caller hands in, the pane's own surface palette, so it travels as bytes.
use crate::flow_geometry::FlowRect;
use crate::viewport::Viewport;
use quantick_appearance::ResolvedTheme;
use quantick_appearance::scene::ScenePrim;

/// Where the pane's bars stand this frame.
#[derive(Debug, Clone, Copy)]
pub struct DividerFrame<'a> {
    /// The candles' own pane, which every mark spans and is clipped to.
    pub pane: FlowRect,
    /// Every slot on the chart, the venue prefix included.
    pub total: usize,
    pub candle_width: f32,
    pub viewport: &'a Viewport,
    /// How many venue bars sit in front of the trade-derived ones.
    pub seam: usize,
}

/// The dashed venue seam and its caption; nothing without a venue prefix,
/// without bars after it, or with the seam off-screen.
#[must_use]
pub fn seam(_frame: &DividerFrame<'_>, _theme: &ResolvedTheme) -> Vec<ScenePrim> {
    Vec::new()
}

/// The solid backfill rule at the first live bar, captioned on both sides;
/// nothing when nothing was backfilled or the rule is off-screen.
#[must_use]
pub fn backfill(
    _frame: &DividerFrame<'_>,
    _boundary: Option<usize>,
    _theme: &ResolvedTheme,
) -> Vec<ScenePrim> {
    Vec::new()
}

/// A dashed mark at the first bar after each gap, captioned with how long
/// nothing was heard. `gaps` yields each gap's resumption time and its
/// duration label; `bars` are the trade-derived bars after the venue prefix.
#[must_use]
pub fn feed_gaps(
    _frame: &DividerFrame<'_>,
    _bars: &[quantick_engine::Bar],
    _gaps: impl IntoIterator<Item = (i64, String)>,
    _theme: &ResolvedTheme,
) -> Vec<ScenePrim> {
    Vec::new()
}

#[cfg(test)]
#[path = "divider_scene/golden_tests.rs"]
mod golden_tests;
