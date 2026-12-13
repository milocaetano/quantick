//! Anchored VWAP: one anchor picks the bar the average starts at; the object shows the
//! volume-weighted average from it to the live edge, with up to three σ-band pairs. The
//! math is the `indicators` kernel ([`AnchoredVwap`](quantick_indicators::native::AnchoredVwap)),
//! replayed into the cache by the window's `avwap::refresh`; this file only paints it.
//!
//! Honesty: an `na` bar breaks the line; the marker sits on the bar that seeds the sums; a
//! pane that cannot name its bar width (`px_per_bar <= 0`) draws only the anchor.

use crate::{MarkScene, MarkShape, pos2, Px, PxRect, RgbaExt, Stroke};
use quantick_chart::style::PremultipliedRgba;
use crate::anchored::{AnchoredAverage as AvwapCache, AverageOutput, AvwapBand};
#[cfg(test)]
use crate::anchored::AvwapCacheKey;
use crate::icons;
use quantick_indicators::SourceId;
use serde::{Deserialize, Serialize};
use std::any::Any;

use super::{DrawContext, DrawingPayload, DrawingStyle, MarkTool, ToolShortcut, drawing_stroke};

pub(super) static TOOL: AnchoredVwapTool = AnchoredVwapTool;

pub(super) struct AnchoredVwapTool;

const PRESET_FORMAT_VERSION: u32 = 1;
/// The kernel's own counts and defaults, re-used so a fourth band pair fails to compile
/// here instead of mis-sizing every cached row.
pub use quantick_indicators::native::{
    AVWAP_BAND_MULTS as AVWAP_DEFAULT_MULTS, AVWAP_BAND_PAIRS,
};
/// Band *lines* fade with distance from the vwap: alphas over `style.color`, not hues.
const BAND_LINE_ALPHA: [f32; AVWAP_BAND_PAIRS] = [0.55, 0.40, 0.30];
/// Band fills as fractions of the style's `fill_alpha`, so the fill slider governs the
/// whole stack.
const BAND_FILL_FRAC: [f32; AVWAP_BAND_PAIRS] = [1.0, 0.65, 0.40];
/// Band line width relative to the vwap's own stroke: the bands frame, the vwap leads.
const BAND_WIDTH_FRAC: f32 = 0.5;
/// Thinnest a band line may be drawn, whatever the vwap's own stroke.
const BAND_MIN_WIDTH_PX: f32 = 0.5;
/// The anchor marker: a ring on the seed bar, wider than the selection handles (3.5 px)
/// so the two never blur together.
const ANCHOR_RADIUS_PX: f32 = 4.0;
const ANCHOR_RING_PX: f32 = 1.5;
/// A fresh anchored VWAP is a derived series: reserved cyan, heavier than the annotation
/// hairline, with enough fill for the default band pair to read.
const AVWAP_DEFAULT_COLOR: PremultipliedRgba = crate::palette::DRAW_CYAN;
const AVWAP_DEFAULT_WIDTH_PX: f32 = 2.0;
const AVWAP_DEFAULT_FILL_ALPHA: u8 = 24;

/// The sources an anchored VWAP may average. Price-scaled only: a VWAP of delta or cvd
/// would put a flow series on the price axis (see `SourceId::is_price_scaled`).
pub const AVWAP_SOURCES: [SourceId; 7] = [
    SourceId::Open,
    SourceId::High,
    SourceId::Low,
    SourceId::Close,
    SourceId::Hl2,
    SourceId::Hlc3,
    SourceId::Ohlc4,
];

/// The versioned on-disk shape of a saved preset: config only, never coordinates or cache.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct AvwapPresetData {
    version: u32,
    /// The source by its dialect name, so the file stays hand-readable.
    source: String,
    band_on: [bool; AVWAP_BAND_PAIRS],
    band_mult: [f64; AVWAP_BAND_PAIRS],
}

#[derive(Debug, Clone)]
pub struct AvwapPayload {
    pub source: SourceId,
    /// The σ-band pairs, nearest first.
    pub bands: [AvwapBand; AVWAP_BAND_PAIRS],
    /// Derived state, refreshed by the window's `avwap::refresh`.
    pub cache: Option<AvwapCache>,
}

impl Default for AvwapPayload {
    /// hlc3 with the 1σ pair on — the kernel's own defaults.
    fn default() -> Self {
        Self {
            source: SourceId::Hlc3,
            bands: [
                AvwapBand {
                    on: true,
                    mult: AVWAP_DEFAULT_MULTS[0],
                },
                AvwapBand {
                    on: false,
                    mult: AVWAP_DEFAULT_MULTS[1],
                },
                AvwapBand {
                    on: false,
                    mult: AVWAP_DEFAULT_MULTS[2],
                },
            ],
            cache: None,
        }
    }
}

impl PartialEq for AvwapPayload {
    /// Config only — the cache is derived (see [`AvwapCache`]).
    fn eq(&self, other: &Self) -> bool {
        self.source == other.source && self.bands == other.bands
    }
}

impl DrawingPayload for AvwapPayload {
    fn clone_box(&self) -> Box<dyn DrawingPayload> {
        Box::new(self.clone())
    }
    fn eq_dyn(&self, other: &dyn DrawingPayload) -> bool {
        other
            .as_any()
            .downcast_ref::<Self>()
            .is_some_and(|other| self == other)
    }
    fn as_any(&self) -> &dyn Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
    fn export_preset(&self) -> Option<toml::Value> {
        toml::Value::try_from(AvwapPresetData {
            version: PRESET_FORMAT_VERSION,
            source: self.source.as_str().to_owned(),
            band_on: [self.bands[0].on, self.bands[1].on, self.bands[2].on],
            band_mult: [self.bands[0].mult, self.bands[1].mult, self.bands[2].mult],
        })
        .ok()
    }
    fn import_preset(&mut self, value: &toml::Value) -> bool {
        let Ok(data) = value.clone().try_into::<AvwapPresetData>() else {
            return false;
        };
        let Some(source) = AVWAP_SOURCES
            .into_iter()
            .find(|source| source.as_str() == data.source)
        else {
            return false;
        };
        if data.version != PRESET_FORMAT_VERSION
            || data.band_mult.iter().any(|mult| !mult.is_finite() || *mult < 0.0)
        {
            return false;
        }
        self.source = source;
        for (pair, band) in self.bands.iter_mut().enumerate() {
            band.on = data.band_on[pair];
            band.mult = data.band_mult[pair];
        }
        true
    }
}

/// x of an absolute slot through the anchor's own position and the pane's bar width.
fn slot_x(anchor_x: f32, anchor_bar: f32, px_per_bar: f32, slot: usize) -> f32 {
    #[allow(clippy::cast_precision_loss)]
    let bar = slot as f32;
    anchor_x + (bar - anchor_bar) * px_per_bar
}

/// The cached slots whose x falls inside `chart_rect`, padded by one so a
/// segment entering from off screen still draws its visible half.
fn visible_rows(
    cache: &AverageOutput<'_>,
    anchor_x: f32,
    anchor_bar: f32,
    px_per_bar: f32,
    chart_rect: PxRect,
) -> std::ops::Range<usize> {
    if cache.rows.is_empty() || px_per_bar <= 0.0 {
        return 0..0;
    }
    let bar_of_x = |x: f32| anchor_bar + (x - anchor_x) / px_per_bar;
    #[allow(clippy::cast_precision_loss)]
    let first = cache.first_slot as f32;
    let lo = (bar_of_x(chart_rect.left()) - first - 1.0).max(0.0);
    let hi = (bar_of_x(chart_rect.right()) - first + 1.0).max(0.0);
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let lo = (lo as usize).min(cache.rows.len());
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let hi = (hi.ceil() as usize + 1).min(cache.rows.len());
    lo..hi.max(lo)
}

/// Stroke a cached column as a polyline, breaking on `na`, never bridging.
#[allow(clippy::too_many_arguments)]
fn stroke_column(
    painter: &mut MarkScene,
    cache: &AverageOutput<'_>,
    range: std::ops::Range<usize>,
    column: usize,
    anchor_x: f32,
    anchor_bar: f32,
    px_per_bar: f32,
    ctxt: &DrawContext<'_>,
    stroke: Stroke,
) {
    let mut run: Vec<Px> = Vec::with_capacity(range.len());
    for index in range {
        let value = cache.rows[index][column];
        if value.is_nan() {
            if run.len() > 1 {
                painter.add(MarkShape::line(std::mem::take(&mut run), stroke));
            } else {
                run.clear();
            }
            continue;
        }
        run.push(pos2(
            slot_x(anchor_x, anchor_bar, px_per_bar, cache.first_slot + index),
            ctxt.scale.y(value),
        ));
    }
    if run.len() > 1 {
        painter.add(MarkShape::line(run, stroke));
    }
}

/// Fill between a band pair's columns, one quad per adjacent slot where both rows have
/// both values.
#[allow(clippy::too_many_arguments)]
fn fill_pair(
    painter: &mut MarkScene,
    cache: &AverageOutput<'_>,
    range: std::ops::Range<usize>,
    pair: usize,
    anchor_x: f32,
    anchor_bar: f32,
    px_per_bar: f32,
    ctxt: &DrawContext<'_>,
    color: PremultipliedRgba,
) {
    let upper = 1 + 2 * pair;
    let lower = upper + 1;
    for index in range.clone() {
        let next = index + 1;
        if !range.contains(&next) {
            break;
        }
        let (u0, l0) = (cache.rows[index][upper], cache.rows[index][lower]);
        let (u1, l1) = (cache.rows[next][upper], cache.rows[next][lower]);
        if u0.is_nan() || l0.is_nan() || u1.is_nan() || l1.is_nan() {
            continue;
        }
        let x0 = slot_x(anchor_x, anchor_bar, px_per_bar, cache.first_slot + index);
        let x1 = slot_x(anchor_x, anchor_bar, px_per_bar, cache.first_slot + next);
        painter.add(MarkShape::convex_polygon(
            vec![
                pos2(x0, ctxt.scale.y(u0)),
                pos2(x1, ctxt.scale.y(u1)),
                pos2(x1, ctxt.scale.y(l1)),
                pos2(x0, ctxt.scale.y(l0)),
            ],
            color,
            Stroke::NONE,
        ));
    }
}

impl MarkTool for AnchoredVwapTool {
    fn id(&self) -> &'static str {
        "anchored-vwap"
    }
    fn name(&self) -> &'static str {
        "Anchored VWAP"
    }
    fn settings_title(&self) -> &'static str {
        "Anchored VWAP settings"
    }
    fn icon(&self) -> &'static str {
        icons::ANCHOR_SIMPLE
    }
    fn hover_text(&self) -> &'static str {
        "Anchored VWAP - click the bar the average starts at (W)"
    }
    fn required_points(&self) -> usize {
        1
    }
    /// The anchor means a bar; the ball stays glued to its candle.
    fn anchor_snap(&self) -> super::AnchorSnap {
        super::AnchorSnap::NearestOhlc
    }
    fn context_menu_label(&self) -> Option<&'static str> {
        Some("Anchor VWAP here")
    }
    fn shortcut(&self) -> Option<ToolShortcut> {
        Some(ToolShortcut {
            key: 'W',
            shift: false,
        })
    }
    fn supports_fill(&self) -> bool {
        true
    }
    /// A VWAP is a price whatever band the click started over.
    fn price_band_only(&self) -> bool {
        true
    }
    fn default_color_token(&self) -> quantick_appearance::Token { quantick_appearance::Token::DrawingVwap }
    fn default_color(&self) -> Option<PremultipliedRgba> {
        Some(AVWAP_DEFAULT_COLOR)
    }
    fn default_width_px(&self) -> Option<f32> {
        Some(AVWAP_DEFAULT_WIDTH_PX)
    }
    fn default_fill_alpha(&self) -> Option<u8> {
        Some(AVWAP_DEFAULT_FILL_ALPHA)
    }
    fn default_payload(&self) -> Box<dyn DrawingPayload> {
        Box::new(AvwapPayload::default())
    }
    fn extra_tab(&self) -> Option<&'static str> {
        Some("VWAP")
    }
    fn paint(
        &self,
        painter: &mut MarkScene,
        chart_rect: PxRect,
        style: DrawingStyle,
        points: &[Px],
        ctxt: &DrawContext<'_>,
    ) {
        let Some(payload) = ctxt.payload.as_any().downcast_ref::<AvwapPayload>() else {
            return;
        };
        let Some(anchor) = points.first().copied() else {
            return;
        };
        let stroke = drawing_stroke(style);
        let anchor_bar = ctxt.anchors.first().map(|point| point.bar);

        if let (Some(cache), Some(anchor_bar), true) =
            (payload.cache.as_ref().map(AvwapCache::output), anchor_bar, ctxt.px_per_bar > 0.0)
        {
            let range = visible_rows(&cache, anchor.x, anchor_bar, ctxt.px_per_bar, chart_rect);
            if !ctxt.halo {
                // Fills behind everything, farthest pair first so the nearer ones layer on top.
                for pair in (0..AVWAP_BAND_PAIRS).rev() {
                    if !payload.bands[pair].on || style.fill_alpha == 0 {
                        continue;
                    }
                    let alpha = (f32::from(style.fill_alpha) * BAND_FILL_FRAC[pair])
                        .round()
                        .clamp(0.0, 255.0);
                    let color = style.color.gamma_multiply(alpha / 255.0);
                    fill_pair(
                        painter,
                        &cache,
                        range.clone(),
                        pair,
                        anchor.x,
                        anchor_bar,
                        ctxt.px_per_bar,
                        ctxt,
                        color,
                    );
                }
                for (pair, line_alpha) in BAND_LINE_ALPHA.iter().enumerate() {
                    if !payload.bands[pair].on {
                        continue;
                    }
                    let band_stroke = Stroke::new(
                        (style.width_px * BAND_WIDTH_FRAC).max(BAND_MIN_WIDTH_PX),
                        style.color.gamma_multiply(*line_alpha),
                    );
                    for column in [1 + 2 * pair, 2 + 2 * pair] {
                        stroke_column(
                            painter,
                            &cache,
                            range.clone(),
                            column,
                            anchor.x,
                            anchor_bar,
                            ctxt.px_per_bar,
                            ctxt,
                            band_stroke,
                        );
                    }
                }
            }
            // The vwap itself — the one stroke the halo pass repaints.
            stroke_column(
                painter,
                &cache,
                range,
                0,
                anchor.x,
                anchor_bar,
                ctxt.px_per_bar,
                ctxt,
                stroke,
            );
        }

        // While selected, the shared anchor handle is the one marker: two concentric
        // rings half a pixel apart read as a smudge.
        if !ctxt.halo && !ctxt.selected {
            // The ring sits on the bar that seeds the sums, at the average's first value,
            // not on the raw click (a click past the newest bar clamps to it). Falls back to
            // the clicked point while no cache exists.
            let marker = match (payload.cache.as_ref().map(AvwapCache::output), anchor_bar) {
                (Some(cache), Some(anchor_bar))
                    if ctxt.px_per_bar > 0.0
                        && cache.rows.first().is_some_and(|row| !row[0].is_nan()) =>
                {
                    pos2(
                        slot_x(anchor.x, anchor_bar, ctxt.px_per_bar, cache.first_slot),
                        ctxt.scale.y(cache.rows[0][0]),
                    )
                }
                _ => anchor,
            };
            if chart_rect.contains(marker) {
                painter.circle_filled(marker, ANCHOR_RADIUS_PX, ctxt.appearance.color(quantick_appearance::Token::Canvas));
                painter.circle_stroke(
                    marker,
                    ANCHOR_RADIUS_PX,
                    Stroke::new(ANCHOR_RING_PX, style.color),
                );
            }
        }
    }
    fn hit_test(
        &self,
        chart_rect: PxRect,
        points: &[Px],
        position: Px,
        radius_px: f32,
        ctxt: &DrawContext<'_>,
    ) -> bool {
        let cache = ctxt.payload.as_any().downcast_ref::<AvwapPayload>()
            .and_then(|payload| payload.cache.as_ref()).map(AvwapCache::output);
        hit_output(chart_rect, points, position, radius_px, ctxt, cache)
    }
    #[cfg(test)]
    fn test_geometry(&self) -> (Vec<Px>, Px) {
        (vec![pos2(200.0, 150.0)], pos2(201.0, 151.0))
    }
}

fn hit_output(
    chart_rect: PxRect, points: &[Px], position: Px,
    radius_px: f32, ctxt: &DrawContext<'_>, cache: Option<AverageOutput<'_>>,
) -> bool {
        let Some(anchor) = points.first().copied() else {
            return false;
        };
        if anchor.distance_sq(position) <= radius_px * radius_px {
            return true;
        }
        // Near the vwap line: compare against the slot under the pointer and its
        // neighbours', so a steep segment stays grabbable between two centres.
        let (Some(cache), Some(anchor_point)) = (cache, ctxt.anchors.first())
        else {
            return false;
        };
        if ctxt.px_per_bar <= 0.0 || !chart_rect.contains(position) {
            return false;
        }
        let bar = anchor_point.bar + (position.x - anchor.x) / ctxt.px_per_bar;
        #[allow(clippy::cast_precision_loss)]
        let offset = bar - cache.first_slot as f32;
        if offset < -1.0 {
            return false;
        }
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        let nearest = offset.max(0.0).round() as usize;
        for index in nearest.saturating_sub(1)..=nearest + 1 {
            let Some(row) = cache.rows.get(index) else {
                continue;
            };
            if row[0].is_nan() {
                continue;
            }
            if (ctxt.scale.y(row[0]) - position.y).abs() <= radius_px {
                return true;
            }
        }
        false
}

#[cfg(test)]
#[path = "anchored_vwap_tests.rs"]
mod anchored_vwap_tests;
