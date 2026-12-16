//! Bands: the value axes of one chart pane, carved once per frame.
//!
//! A *band* is a region of a chart pane that owns a value axis — the candles'
//! price band, plus one per expanded indicator pane. Drawings are placed,
//! projected, picked and painted band by band, so a CVD level is a CVD level
//! everywhere it is touched.
//!
//! This module is the docking point: a future band that is neither the
//! candles nor an indicator pane (a volume profile, a second price band in a
//! comparison layout) is a new arm in [`carve`] and a new variant beside it,
//! and `pane.rs` keeps only consuming what it is handed.
//!
//! The invariant the whole feature rests on lives here: a band's drawings and
//! a band's curve project through the *same* `PriceScale`, built from the
//! range the renderer actually drew. A level that has drifted off the curve
//! it annotates is a lie, and the only way to make the drift impossible
//! rather than unlikely is for both to read one object.

use std::sync::Arc;

use eframe::egui;

use crate::chart::PriceScale;
use crate::drawings::px_rect;
use crate::plot_area::PlotAreas;
use quantick_chart::indicator_views::IndicatorViews;
use quantick_drawings::DrawingBand;
pub use quantick_drawings::gesture::{
    Band, BandLabel, Bands, band_at, band_of, drawing_in_band, label_for, pane_key,
};

/// What the price band is called where a band has to name itself.
pub const PRICE_BAND_LABEL: &str = "price";
pub use quantick_drawings::gesture::COLLAPSED_BAND_REFUSAL;
/// Said by a band that has no range yet. An indicator pane already writes
/// "warming up" across its own centre, so the cursor only has to stop
/// pretending; the candles say the same thing in their empty-chart notice.
pub const WARMING_BAND_REFUSAL: &str = "no values yet - still warming up";

/// What the price band needs from the pane that owns it.
pub struct PriceBand {
    /// The drawable rows of the candles: their rect minus the live lane.
    pub rect: egui::Rect,
    /// The range the candles were drawn with, after the trader's own zoom.
    pub range: Option<(f64, f64)>,
    /// Top and bottom of the candles' plot, which the scale maps onto.
    pub top: f32,
    pub bottom: f32,
    /// Whether the candles are drawn upside down. The band's scale has to
    /// carry it, or a drawing would anchor at the mirror of the price the
    /// click named.
    pub inverted: bool,
}

/// Carve one chart pane into its bands.
///
/// The indicator scale is built from `view.scale.resolve(last_auto)` — the
/// range the renderer actually drew — and never from `last_auto` alone, which
/// is only the auto-fit before the trader's own zoom.
///
/// Per-frame cost: one pass over at most [`quantick_chart::indicator_views::MAX_PANES`]
/// panes; a handful of `f32`, one `Arc` refcount bump per band, and no heap
/// allocation at all when `out` is reused. Nothing here is on the per-trade
/// or per-depth path.
pub fn carve(
    out: &mut Bands,
    price: &PriceBand,
    indicators: &IndicatorViews,
    areas: &PlotAreas,
    price_label: &Arc<str>,
) {
    out.clear();
    out.push(Band {
        key: DrawingBand::Price,
        rect: px_rect(price.rect),
        scale: price.range.map(|(lo, hi)| {
            PriceScale::from_range(lo, hi, price.top, price.bottom).with_inverted(price.inverted)
        }),
        label: Arc::clone(price_label),
        refusal: (price.range.is_none()).then_some(WARMING_BAND_REFUSAL),
    });
    let collapsed: [bool; quantick_chart::indicator_views::MAX_PANES] = std::array::from_fn(|i| {
        areas
            .indicator_panes
            .get(i)
            .is_some_and(|slot| slot.collapsed)
    });
    for (view, slot) in indicators.visible_panes().zip(&areas.indicator_panes) {
        let key = DrawingBand::Indicator(pane_key(view));
        let rect = egui::Rect::from_min_max(
            egui::pos2(price.rect.left(), slot.rect.top()),
            egui::pos2(price.rect.right(), slot.rect.bottom()),
        );
        let range = view.last_auto.map(|auto| view.scale.resolve(auto));
        // A band that cannot honestly place an anchor says so before the
        // press, through the cursor — never by swallowing a click. The rule
        // is the one an operator's call reads, so neither draws where the
        // other is refused.
        let refusal = quantick_drawings::gesture::band_refusal(indicators, &collapsed, &key)
            .or_else(|| range.is_none().then_some(WARMING_BAND_REFUSAL));
        out.push(Band {
            key,
            rect: px_rect(rect),
            scale: range
                .filter(|_| !slot.collapsed)
                .map(|(lo, hi)| PriceScale::from_range(lo, hi, rect.top(), rect.bottom())),
            label: view.label_shared(),
            refusal,
        });
    }
}

/// Inputs for the band's current carve; cached bands remain a separate read.
pub(crate) struct BandGeometry<'a> {
    pub auto_range: Option<(f64, f64)>,
    pub price_view: &'a crate::price_view::PriceView,
    pub candles_right: Option<f32>,
    pub indicators: &'a IndicatorViews,
    pub price_label: &'a Arc<str>,
}
impl BandGeometry<'_> {
    pub fn carve(&self, areas: &PlotAreas, out: &mut Bands) {
        carve(
            out,
            &PriceBand {
                rect: drawing_area(areas.chart, self.candles_right),
                range: self.auto_range.map(|auto| self.price_view.resolve(auto)),
                top: areas.chart.top(),
                bottom: areas.chart.bottom(),
                inverted: self.price_view.is_inverted(),
            },
            self.indicators,
            areas,
            self.price_label,
        );
    }
    pub fn bands(&self, areas: &PlotAreas) -> Bands {
        let mut out = Bands::new();
        self.carve(areas, &mut out);
        out
    }
}
pub(crate) fn drawing_area(chart: egui::Rect, candles_right: Option<f32>) -> egui::Rect {
    let right = candles_right
        .unwrap_or(chart.right())
        .clamp(chart.left(), chart.right());
    egui::Rect::from_min_max(chart.min, egui::pos2(right, chart.bottom()))
}
#[cfg(any(feature = "drawing-harness", test))]
pub(crate) fn samples_at(indicators: &IndicatorViews, slot: usize) -> Vec<(DrawingBand, f64)> {
    indicators
        .visible_panes()
        .filter_map(|view| {
            let value = view
                .columns
                .iter()
                .find_map(|column| column.get(slot).copied().filter(|v| v.is_finite()))?;
            Some((DrawingBand::Indicator(pane_key(view)), value))
        })
        .collect()
}
pub(crate) fn selected_value_per_px(
    drawings: &crate::drawings::Drawings,
    bands: &[Band],
) -> Option<f64> {
    let drawing = drawings.items().get(drawings.selected()?)?;
    let band = band_of(bands, drawing)?;
    let scale = band.scale?;
    let (lo, hi) = scale.range();
    let per_px = (hi - lo) / f64::from(band.rect.height().max(1.0));
    // Signed for the *screen* gesture: an upward step raises the value on
    // an upright band and lowers it on an inverted one, so the arrows
    // keep moving the object the way the key points.
    Some(if scale.is_inverted() { -per_px } else { per_px })
}
