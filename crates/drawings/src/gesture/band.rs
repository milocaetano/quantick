//! A band: one value axis of one chart pane, as the gestures read it. The
//! window carves a pane into bands each frame (price, plus one per expanded
//! indicator pane); drawings are placed, picked and painted band by band,
//! through the same `PriceScale` the band's curve was drawn with.

use std::sync::Arc;

use quantick_chart::indicator_views::{IndicatorView, IndicatorViews, MAX_PANES};
use smallvec::SmallVec;

use super::Mark;
use crate::chart::PriceScale;
use crate::{DrawingBand, PaneKey, Px, PxRect, ValueUnit};

/// Most bands a chart pane can carry: the candles plus every indicator pane.
pub const MAX_BANDS: usize = 1 + MAX_PANES;

/// Inline for every real chart, so a per-frame carve never allocates.
pub type Bands = SmallVec<[Band; MAX_BANDS]>;

/// One value axis of one chart pane.
pub struct Band {
    /// The identity an object anchored here stores.
    pub key: DrawingBand,
    /// The drawable rows: the band's own height, x-clipped at the live lane.
    pub rect: PxRect,
    /// The scale this band's curve was drawn with. `None` while the band has
    /// nothing to project against.
    pub scale: Option<PriceScale>,
    /// For readouts and the inspector title; shared, since the carve runs
    /// twice per pane per frame.
    pub label: Arc<str>,
    /// Why the band refuses an anchor right now, if it does.
    pub refusal: Option<&'static str>,
}

impl Band {
    #[must_use]
    pub fn drawable(&self) -> bool {
        self.refusal.is_none() && self.scale.is_some()
    }

    #[must_use]
    pub fn unit(&self) -> ValueUnit<'_> {
        match self.key {
            DrawingBand::Price => ValueUnit::Price,
            // A time-only object's unit is never read; name the band anyway.
            DrawingBand::Indicator(_) | DrawingBand::AllBands => ValueUnit::Indicator(&self.label),
        }
    }
}

/// The durable identity of the pane `view` draws in: the band key an object
/// anchored there stores. Both halves are fixed at birth, so changes to other
/// indicators never move a drawing off its pane.
#[must_use]
pub fn pane_key(view: &IndicatorView) -> PaneKey {
    PaneKey {
        kind: Arc::clone(&view.kind),
        ordinal: view.ordinal,
    }
}

/// Said by a collapsed pane, which has 20 px of strip and no axis to place
/// an anchor against.
pub const COLLAPSED_BAND_REFUSAL: &str = "collapsed - click the chevron to draw here";
/// Said for an indicator band the pane does not carve: hidden, removed, or
/// never added.
pub const ABSENT_BAND_REFUSAL: &str = "this chart shows no such indicator pane";

/// Why the pane whose indicators are `views` takes no anchor on `band` right
/// now; `None` when it does. `collapsed` is the layout's verdict on each
/// visible pane, top to bottom. The one rule the window's carve and an
/// operator's call both read: price and time-only always take one, an
/// indicator band while its indicator has an expanded pane.
#[must_use]
pub fn band_refusal(
    views: &IndicatorViews,
    collapsed: &[bool],
    band: &DrawingBand,
) -> Option<&'static str> {
    let DrawingBand::Indicator(key) = band else {
        return None;
    };
    match views
        .visible_panes()
        .position(|view| *view.kind == *key.kind && view.ordinal == key.ordinal)
    {
        None => Some(ABSENT_BAND_REFUSAL),
        Some(index) => collapsed
            .get(index)
            .copied()
            .unwrap_or(false)
            .then_some(COLLAPSED_BAND_REFUSAL),
    }
}

/// The carved band an anchor named by `key` goes on: refused when the pane
/// is not carved or is collapsed, `Ok(None)` while it is still warming up.
pub fn asked_band<'a>(
    bands: &'a [Band],
    key: &DrawingBand,
) -> Result<Option<&'a Band>, &'static str> {
    let band = bands
        .iter()
        .find(|band| band.key == *key)
        .ok_or(ABSENT_BAND_REFUSAL)?;
    if band.refusal == Some(COLLAPSED_BAND_REFUSAL) {
        return Err(COLLAPSED_BAND_REFUSAL);
    }
    Ok(band.scale.is_some().then_some(band))
}

/// The band under a pointer, drawable or not: a refusing band still owns its
/// pixels, so the cursor can explain the refusal.
#[must_use]
pub fn band_at(bands: &[Band], pos: Px) -> Option<&Band> {
    bands.iter().find(|band| band.rect.contains(pos))
}

/// The band an existing object is anchored to, when it is on the chart now.
/// `None` is the parked case: the object neither paints nor hit-tests, and is
/// not deleted.
#[must_use]
pub fn band_of<'a>(bands: &'a [Band], drawing: &Mark) -> Option<&'a Band> {
    match &drawing.band {
        // A time-only object has no value axis, so it has no home band;
        // callers that need one take the first, and painters take them all.
        DrawingBand::AllBands => bands.first(),
        key => bands.iter().find(|band| &band.key == key),
    }
}

/// Whether `drawing` takes part in `band`: its own band, or any band when it
/// is time-only. Hit-testing never crosses bands.
#[must_use]
pub fn drawing_in_band(drawing: &Mark, band: &Band) -> bool {
    drawing.band == DrawingBand::AllBands || drawing.band == band.key
}

/// The magnet's candidates on an indicator band: every value the pane plots
/// at this bar, plus zero (many pane series are signed). Out-of-reach
/// candidates snap nothing.
#[must_use]
pub fn magnet_value_of(
    view: &IndicatorView,
    row: usize,
    pointer_y: f32,
    scale: &PriceScale,
    reach_px: f32,
) -> Option<f64> {
    view.columns
        .iter()
        .filter_map(|column| column.get(row).copied())
        .chain(std::iter::once(0.0))
        .filter(|value| value.is_finite())
        .filter_map(|value| {
            let distance = (scale.y(value) - pointer_y).abs();
            (distance <= reach_px).then_some((distance, value))
        })
        .min_by(|left, right| left.0.total_cmp(&right.0))
        .map(|(_, value)| value)
}

#[cfg(test)]
#[path = "band_tests.rs"]
mod tests;
