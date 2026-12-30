//! Fixed range volume profile: two anchors pick a bar range, the object shows where inside
//! it the volume traded. The anchors carry time; the rows span the prices the range printed.
//! The engine folds ([`VolumeProfile::merge`]); this file projects and paints what
//! `frvp::refresh` cached in the payload.
//!
//! Honesty rules the paint keeps: a range with no tape says so instead of looking quiet;
//! every profile names its bar count; partial coverage is spoken (`N of M bars`); the range
//! folded is the rectangle drawn (an anchor's integer bar is a candle's centre, see
//! [`crate::frvp::refresh`]); a cap-coarsened profile names its row width.

use crate::{Align2, FontSpec, MarkScene, pos2, Px, PxRect, vec2};
use quantick_chart::style::PremultipliedRgba;
use crate::icons;
#[cfg(test)]
use crate::anchored::FrvpCacheKey;
use crate::anchored::{LevelPrices, ProfileOutput, RangeProfile as FrvpCache};
use quantick_engine::{ValueArea, VolumeProfile};
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};
use std::any::Any;

use super::measure_core::MEASURE_FAMILY;
use super::{Constrain, DrawContext, DrawingPayload, DrawingStyle, MarkTool, Handles};
use crate::chart::to_f64;
use quantick_appearance::{Token, FontRole};

mod geometry;
mod paint;

use paint::{FrvpPass, paint_body};

pub(super) static TOOL: FixedRangeProfile = FixedRangeProfile;

pub(super) struct FixedRangeProfile;

const PRESET_FORMAT_VERSION: u32 = 1;
pub const DEFAULT_VALUE_AREA_PCT: u8 = 70;
const DEFAULT_WIDTH_FRAC: f32 = 0.30;
pub const MIN_WIDTH_FRAC: f32 = 0.10;
pub const MAX_WIDTH_FRAC: f32 = 1.0;
const LABEL_SIZE_PX: f32 = 10.0;
/// Gap between the range's geometry and its text plates.
const LABEL_OFFSET_PX: f32 = 4.0;
/// The resize handles never sit closer than this to the band's edges, so
/// they stay grabbable however tall the profile is.
const HANDLE_EDGE_MARGIN_PX: f32 = 8.0;
const VA_DASH_PX: f32 = 4.0;
const VA_GAP_PX: f32 = 3.0;
/// Row fills inside vs outside the value area: the area is read by weight, not outline.
const ROW_ALPHA_IN_VA: f32 = 0.55;
const ROW_ALPHA_OUT_VA: f32 = 0.30;
/// Silhouette ink weights: over the heatmap the value area is read by stroke width and
/// brightness instead of the fill alphas a variable background destroys.
const OUTLINE_IN_VA_PX: f32 = 1.9;
const OUTLINE_OUT_VA_PX: f32 = 1.25;
const OUTLINE_OUT_VA_BRIGHTNESS: f32 = 0.6;

/// The versioned on-disk shape of a saved preset: only the tool-owned config, never
/// coordinates or cache.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct FrvpPresetData {
    version: u32,
    value_area_pct: u8,
    width_frac: f32,
    show_value_area: bool,
    show_poc: bool,
    delta_coloring: bool,
    #[serde(default, rename = "labels")] // `show_labels` was never an opt-in
    show_labels: bool,
    /// Added after v1 presets shipped; absent in older files, so it defaults.
    #[serde(default)]
    extend_right: bool,
    /// Older presets default to the outline over the map.
    #[serde(default = "default_true")]
    outline_over_heatmap: bool,
    /// Older presets default to approximating, since the label speaks whenever it happens.
    #[serde(default = "default_true")]
    approximate_history: bool,
}

fn default_true() -> bool {
    true
}

#[derive(Debug, Clone)]
pub struct FrvpPayload {
    pub value_area_pct: u8,
    /// Histogram width as a fraction of the range width at full volume.
    pub width_frac: f32,
    pub show_value_area: bool,
    pub show_poc: bool,
    /// Split each row into its buy and sell quantities instead of one bar.
    pub delta_coloring: bool,
    pub show_labels: bool,
    /// The developing mode: the range's right edge is the newest bar (forming one included),
    /// whatever the second anchor says. The anchors are untouched, so switching it off
    /// restores the drawn range.
    pub extend_right: bool,
    /// Over the liquidity heatmap, draw a silhouette (double stroke over an untouched map)
    /// instead of a fill. Off = always fill.
    pub outline_over_heatmap: bool,
    /// Venue-history candles (no tape) join the fold as ladders spread over each candle's
    /// high–low, labeled `approximated from OHLC`. Off = those bars contribute nothing.
    pub approximate_history: bool,
    /// Derived state, refreshed by `frvp::refresh`; see [`FrvpCache`].
    pub cache: Option<FrvpCache>,
    /// Render-only heat boundary; never part of the computational key.
    pub heat_first_slot: Option<usize>,
}

impl Default for FrvpPayload {
    fn default() -> Self {
        Self {
            value_area_pct: DEFAULT_VALUE_AREA_PCT,
            width_frac: DEFAULT_WIDTH_FRAC,
            show_value_area: true,
            show_poc: true,
            delta_coloring: false,
            show_labels: false,
            extend_right: false,
            outline_over_heatmap: true,
            approximate_history: true,
            cache: None,
            heat_first_slot: None,
        }
    }
}

impl PartialEq for FrvpPayload {
    /// Config only — the cache is derived, and a refresh that changed it must
    /// not look like an edit (`Drawings::record` compares snapshots).
    fn eq(&self, other: &Self) -> bool {
        self.value_area_pct == other.value_area_pct
            && self.width_frac == other.width_frac
            && self.show_value_area == other.show_value_area
            && self.show_poc == other.show_poc
            && self.delta_coloring == other.delta_coloring
            && self.show_labels == other.show_labels
            && self.extend_right == other.extend_right
            && self.outline_over_heatmap == other.outline_over_heatmap
            && self.approximate_history == other.approximate_history
    }
}

impl DrawingPayload for FrvpPayload {
    /// The clone carries the config and **drops the cache**: every undo step snapshots every
    /// drawing, and the cache is excluded from equality and rebuilt by the next refresh, so
    /// copying it would only hold megabytes of dead history per object.
    fn clone_box(&self) -> Box<dyn DrawingPayload> {
        Box::new(Self {
            cache: None,
            heat_first_slot: None,
            ..self.clone()
        })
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
        toml::Value::try_from(FrvpPresetData {
            version: PRESET_FORMAT_VERSION,
            value_area_pct: self.value_area_pct,
            width_frac: self.width_frac,
            show_value_area: self.show_value_area,
            show_poc: self.show_poc,
            delta_coloring: self.delta_coloring,
            show_labels: self.show_labels,
            extend_right: self.extend_right,
            outline_over_heatmap: self.outline_over_heatmap,
            approximate_history: self.approximate_history,
        })
        .ok()
    }
    fn import_preset(&mut self, value: &toml::Value) -> bool {
        let Ok(data) = value.clone().try_into::<FrvpPresetData>() else {
            return false;
        };
        if data.version != PRESET_FORMAT_VERSION
            || data.value_area_pct == 0
            || data.value_area_pct > 100
            || !data.width_frac.is_finite()
        {
            return false;
        }
        self.value_area_pct = data.value_area_pct;
        self.width_frac = data.width_frac.clamp(MIN_WIDTH_FRAC, MAX_WIDTH_FRAC);
        self.show_value_area = data.show_value_area;
        self.show_poc = data.show_poc;
        self.delta_coloring = data.delta_coloring;
        self.show_labels = data.show_labels;
        self.extend_right = data.extend_right;
        self.outline_over_heatmap = data.outline_over_heatmap;
        self.approximate_history = data.approximate_history;
        true
    }
}

/// The horizontal edges of the range, in screen space. In the developing mode the right
/// edge is the newest covered bar, found by extending the anchors' affine bar→x line.
fn range_edges(payload: &FrvpPayload, points: &[Px], ctxt: &DrawContext<'_>) -> (f32, f32) {
    let left = points[0].x.min(points[1].x);
    let mut right = points[0].x.max(points[1].x);
    if payload.extend_right
        && let Some(cache) = payload.cache.as_ref().map(FrvpCache::output)
        && let [a, b, ..] = ctxt.anchors
    {
        let bar_span = b.bar - a.bar;
        if bar_span.abs() > f32::EPSILON {
            let slot_width = (points[1].x - points[0].x) / bar_span;
            // The newest covered slot's trailing edge: centre `end_slot` plus half a slot, the
            // centre-is-the-integer convention the fold reads anchors with.
            #[allow(clippy::cast_precision_loss)]
            let live_x = points[0].x + (cache.key.end_slot as f32 + 0.5 - a.bar) * slot_width;
            right = right.max(live_x);
        }
    }
    (left, right)
}

/// The status line under a range, in the footprint legend's language. The bar count is
/// unconditional: a `vol` figure without its span cannot be compared with another's.
fn status_line(
    profile: &VolumeProfile,
    cache: &ProfileOutput<'_>,
    payload: &FrvpPayload,
    outline_active: bool,
) -> String {
    let mut status = format!(
        "vol {} · Δ {} · rows {}",
        fmt_qty(profile.total_volume()),
        fmt_signed_qty(profile.total_delta()),
        profile.group()
    );
    if profile.is_aggregated() {
        // The rows are coarser than the capture grid; spoken, like the footprint legend.
        status.push_str(" · grouped");
    }
    status.push_str(&format!(
        " · {} {}",
        cache.bars_total,
        if cache.bars_total == 1 { "bar" } else { "bars" }
    ));
    if payload.extend_right {
        status.push_str(" · to live");
    }
    if cache.key.include_partial {
        // A forming bar holds only what has traded so far; without this the same range
        // reads differently a second later for no stated reason.
        status.push_str(" · incl. forming bar");
    }
    if cache.bars_partly_covered > 0 {
        // The tape's first bar opened mid-interval and holds less than its interval; the
        // shortfall is unmeasurable here, so it is named, not topped up.
        status.push_str(" · first tape bar partly covered");
    }
    if cache.folding {
        // Still folding: stated before the coverage caveat, which would count the same
        // unfolded bars as "missing". Progress and coverage keep different verbs.
        status.push_str(&format!(
            " · loading {} of {} bars",
            cache.bars_folded, cache.bars_total
        ));
    } else if cache.bars_covered + cache.bars_approximated < cache.bars_total {
        status.push_str(&format!(
            " · profile from {} of {} bars",
            cache.bars_covered + cache.bars_approximated,
            cache.bars_total
        ));
    }
    if cache.bars_approximated > 0 {
        // Venue candles joined without tape: named at the point of reading as a count of
        // approximated bars, never as a coverage reassurance.
        status.push_str(&format!(
            " · {} of {} approximated from OHLC",
            cache.bars_approximated, cache.bars_total
        ));
    }
    if cache.key.side_inferred {
        // The delta and buy/sell split rest on guessed aggressor sides.
        status.push_str(" · side inferred");
    }
    if outline_active {
        // The object changed its look on its own; the app says why.
        status.push_str(" · outline over heatmap");
    }
    status
}

/// x of a bar coordinate through the anchors' affine bar→x map. `None` when the anchors
/// share a bar.
fn bar_x(points: &[Px], anchors: &[super::ChartPoint], bar: f32) -> Option<f32> {
    let (a, b) = (anchors.first()?, anchors.get(1)?);
    let span = b.bar - a.bar;
    if span.abs() <= f32::EPSILON {
        return None;
    }
    let slot_width = (points[1].x - points[0].x) / span;
    Some(points[0].x + (bar - a.bar) * slot_width)
}

/// Text with a glyph knockout: painted four times offset in the casing colour and once in
/// its own, so no plate covers the map.
fn knockout_text(
    painter: &mut MarkScene,
    ctxt: &DrawContext<'_>,
    pos: Px,
    anchor: Align2,
    text: &str,
    color: PremultipliedRgba,
) {
    let font = FontSpec::themed(ctxt.appearance, FontRole::Body, LABEL_SIZE_PX);
    let corner = anchor.anchor_size(pos, ctxt.text.size(text, font)).min;
    for offset in [
        vec2(-1.0, 0.0),
        vec2(1.0, 0.0),
        vec2(0.0, -1.0),
        vec2(0.0, 1.0),
    ] {
        painter.text(corner + offset, Align2::LEFT_TOP, text, font, ctxt.appearance.color(Token::Casing));
    }
    painter.text(corner, Align2::LEFT_TOP, text, font, color);
}

/// Where a left-aligned label `width` px wide must start to stay inside `bounds`.
///
/// Clipping the tail would hide the caveats and make the `vol` figure read as complete.
/// The left edge wins when the label is wider than the pane: the head (`vol`, `Δ`) is
/// what a truncated read must keep.
fn clamped_label_x(preferred_x: f32, width: f32, bounds: PxRect) -> f32 {
    (preferred_x.min(bounds.right() - width)).max(bounds.left())
}

/// The same clamp down the price axis: a long range's bottom can lie below the pane,
/// taking the caveats with it.
///
/// Only clamped while some part of the object is on screen: a caption with no visible
/// object under it names something the trader cannot see.
fn clamped_label_y(preferred_y: f32, span: (f32, f32), height: f32, bounds: PxRect) -> f32 {
    let (top, bottom) = span;
    if bottom < bounds.top() || top > bounds.bottom() {
        return preferred_y;
    }
    (preferred_y.min(bounds.bottom() - height)).max(bounds.top())
}

/// [`knockout_text`] that clamps inside `bounds`, reading the width off the galley it
/// paints, so no extra layout is spent per frame.
fn knockout_text_within(
    painter: &mut MarkScene,
    ctxt: &DrawContext<'_>,
    pos: Px,
    text: &str,
    color: PremultipliedRgba,
    bounds: PxRect,
    object_span: (f32, f32),
) {
    let font = FontSpec::themed(ctxt.appearance, FontRole::Body, LABEL_SIZE_PX);
    let size = ctxt.text.size(text, font);
    let x = clamped_label_x(pos.x, size.x, bounds);
    let y = clamped_label_y(pos.y, object_span, size.y, bounds);
    let corner = Align2::LEFT_TOP.anchor_size(pos2(x, y), size).min;
    for offset in [
        vec2(-1.0, 0.0),
        vec2(1.0, 0.0),
        vec2(0.0, -1.0),
        vec2(0.0, 1.0),
    ] {
        painter.text(corner + offset, Align2::LEFT_TOP, text, font, ctxt.appearance.color(Token::Casing));
    }
    painter.text(corner, Align2::LEFT_TOP, text, font, color);
}

/// The vertical span the object occupies: the profile's own price extent, else the
/// anchors' heights (a draft or an empty range).
fn price_extent(
    payload: &FrvpPayload,
    points: &[Px],
    ctxt: &DrawContext<'_>,
) -> (f32, f32) {
    if let Some((profile, _)) = payload
        .cache
        .as_ref()
        .and_then(|cache| cache.output().profile)
        && let (Some((&low, _)), Some((&high, _))) = (
            profile.levels().first_key_value(),
            profile.levels().last_key_value(),
        )
    {
        let top = ctxt.scale.y(to_f64(profile.bucket_price(high + 1)));
        let bottom = ctxt.scale.y(to_f64(profile.bucket_price(low)));
        return (top.min(bottom), top.max(bottom));
    }
    let ys: Vec<f32> = points.iter().map(|point| point.y).collect();
    let top = ys.iter().copied().fold(f32::INFINITY, f32::min);
    let bottom = ys.iter().copied().fold(f32::NEG_INFINITY, f32::max);
    (top, bottom)
}

/// Row height from the scale's f64 density × the profile's group, never `y(a) - y(b)`,
/// whose f32 rounding drifts across a tall ladder.
fn row_height(profile: &VolumeProfile, ctxt: &DrawContext<'_>) -> f32 {
    #[allow(clippy::cast_possible_truncation)]
    let height = (ctxt.scale.px_per_price() * to_f64(profile.group())) as f32;
    height.max(1.0)
}

fn fmt_qty(value: Decimal) -> String {
    crate::chart::compact_value(to_f64(value))
}

/// A signed quantity, with the `+` written out: delta's sign *is* the reading, and a bare
/// hyphen at 10 px was misread. Zero is written unsigned.
fn fmt_signed_qty(value: Decimal) -> String {
    let body = fmt_qty(value);
    if value > Decimal::ZERO {
        format!("+{body}")
    } else {
        body
    }
}

impl MarkTool for FixedRangeProfile {
    /// Floor to ceiling: the anchors say *when*, the drawing covers every
    /// price on screen. See [`MarkTool::painted_bounds`].
    fn painted_bounds(&self, anchors: PxRect, chart: PxRect) -> PxRect {
        PxRect::from_min_max(
            pos2(anchors.left(), chart.top()),
            pos2(anchors.right(), chart.bottom()),
        )
    }
    fn id(&self) -> &'static str {
        crate::frvp::TOOL_ID
    }
    fn name(&self) -> &'static str {
        "Fixed range volume profile"
    }
    fn settings_title(&self) -> &'static str {
        "Fixed range volume profile settings"
    }
    fn icon(&self) -> &'static str {
        icons::CHART_BAR_HORIZONTAL
    }
    fn hover_text(&self) -> &'static str {
        "Fixed range volume profile - two bars, volume by price with POC and value area"
    }
    fn required_points(&self) -> usize {
        2
    }
    fn placement_hint(&self, placed: usize) -> Option<&'static str> {
        (placed == 1).then_some("click the other end of the range")
    }
    fn family(&self) -> Option<super::ToolFamily> {
        Some(MEASURE_FAMILY)
    }
    fn supports_fill(&self) -> bool {
        false
    }
    fn default_color_token(&self) -> Token {
        Token::DrawingProfile
    }
    /// Profile rows are prices: started over an indicator band, the object still belongs to
    /// the candles' price axis.
    fn price_band_only(&self) -> bool {
        true
    }
    fn default_payload(&self) -> Box<dyn DrawingPayload> {
        Box::new(FrvpPayload::default())
    }
    fn extra_tab(&self) -> Option<&'static str> {
        Some("Profile")
    }
    fn paint(
        &self,
        painter: &mut MarkScene,
        chart_rect: PxRect,
        style: DrawingStyle,
        points: &[Px],
        ctxt: &DrawContext<'_>,
    ) {
        paint_body(painter, chart_rect, style, points, ctxt, FrvpPass::Over);
    }

    /// The histogram goes under the candles — see [`FrvpPass`].
    fn paint_under(
        &self,
        painter: &mut MarkScene,
        chart_rect: PxRect,
        style: DrawingStyle,
        points: &[Px],
        ctxt: &DrawContext<'_>,
    ) {
        paint_body(painter, chart_rect, style, points, ctxt, FrvpPass::Under);
    }
    fn hit_test(
        &self,
        chart_rect: PxRect,
        points: &[Px],
        position: Px,
        radius_px: f32,
        ctxt: &DrawContext<'_>,
    ) -> bool {
        geometry::hit_profile(chart_rect, points, position, radius_px, ctxt)
    }

    fn handle_hit_radius(&self, radius_px: f32, ctxt: &DrawContext<'_>) -> Option<f32> {
        ctxt.selected.then_some(radius_px.min(
            super::SELECTED_ANCHOR_RADIUS_PX
                + super::SELECTED_ANCHOR_RING_WIDTH_PX / 2.0
                + geometry::HIT_SLOP_PX,
        ))
    }

    /// The grab points live on the object, not the anchors, whose heights are arbitrary
    /// since the data owns the price axis. Each handle keeps its anchor's x and centres in
    /// the drawn extent, so it is visible whenever the object is.
    fn handles(
        &self,
        chart_rect: PxRect,
        points: &[Px],
        ctxt: &DrawContext<'_>,
    ) -> Option<Handles> {
        let payload = ctxt.payload.as_any().downcast_ref::<FrvpPayload>()?;
        if points.len() < 2 {
            return None;
        }
        // Centre of the *visible* slice of the extent, or a profile taller than the
        // viewport would hide the handles.
        let (top, bottom) = price_extent(payload, points, ctxt);
        let visible_top = top.max(chart_rect.top());
        let visible_bottom = bottom.min(chart_rect.bottom());
        let mid = if visible_top <= visible_bottom {
            (visible_top + visible_bottom) / 2.0
        } else {
            chart_rect.center().y
        };
        let (low, high) = (
            chart_rect.top() + HANDLE_EDGE_MARGIN_PX,
            chart_rect.bottom() - HANDLE_EDGE_MARGIN_PX,
        );
        let mid = if low <= high {
            mid.clamp(low, high)
        } else {
            chart_rect.center().y
        };
        Some(Handles::from_slice(&[
            pos2(points[0].x, mid),
            pos2(points[1].x, mid),
        ]))
    }

    /// A handle drag moves the grabbed edge's anchor in time and keeps its price, which the
    /// profile ignores.
    fn drag_handle(
        &self,
        _chart_rect: PxRect,
        points: &[Px],
        handle: usize,
        to: Px,
        _ctxt: &DrawContext<'_>,
        // A range is two instants and no angle; nothing to hold level.
        _constrain: Constrain,
    ) -> Option<Handles> {
        if points.len() < 2 || handle >= 2 {
            return None;
        }
        let mut anchors = Handles::from_slice(points);
        anchors[handle].x = to.x;
        Some(anchors)
    }

    #[cfg(test)]
    fn test_geometry(&self) -> (Vec<Px>, Px) {
        (
            vec![pos2(100.0, 100.0), pos2(250.0, 200.0)],
            // On the left edge, inside the anchors' vertical span.
            pos2(100.0, 150.0),
        )
    }
}

#[cfg(test)]
#[path = "fixed_range_profile_tests.rs"]
mod fixed_range_profile_tests;
