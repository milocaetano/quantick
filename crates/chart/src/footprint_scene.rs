//! Drawing the candle footprint layer: the LOD ladder, the display grouping
//! and the marks that survive zoom-out.
//!
//! The design in one paragraph: the effective
//! detail level is the *minimum* of what the candle width and the price-row
//! height allow, stepped discretely with a dead band so continuous zooming
//! never flickers between modes; before dropping a level the renderer first
//! coarsens the display grouping — an **integer** multiple of the capture
//! grid, so merging rows is exact arithmetic, and zero-anchored buckets keep
//! every bar's rows horizontally aligned. What survives zoom-out, in order:
//! stacked-imbalance zones, the POC, nothing else. No digits below
//! [`DetailLevel::Compact`], no fades anywhere: a half-transparent number is
//! illegible and present at the same time.
//!
//! Everything that decides (levels, grouping, zone coalescing, quantity
//! formatting) is a pure function tested without egui — the level ladder in
//! [`crate::footprint_lod`], the ladder arithmetic in
//! [`crate::footprint_projection`]; only the paint list itself is built here, and
//! the window's one scene painter turns it into shapes.

use std::collections::BTreeMap;

use quantick_appearance::FontRole;
use quantick_appearance::Token;
use quantick_appearance::heat::HeatRamp;
use quantick_appearance::scene::{Align, Ink, ScenePrim, TextMeasure};
use quantick_engine::{BarFootprint, FootprintLevel, Side, StackedZone};
use rust_decimal::Decimal;
use rust_decimal::prelude::ToPrimitive as _;

use crate::flow_geometry::FlowRect;
use crate::footprint_legend::{LegendFacts, legend_text};
use crate::footprint_lod::typography::FootprintText;
use crate::footprint_lod::{DetailLevel, GROUP_SNAP, height_to_split, with_poc_floor};
use crate::footprint_projection::{
    ADAPTIVE_FLOOR_BARS, ZoneMark, adaptive_min_qty, bar_delta, coalesce_zones, fmt_delta, fmt_qty,
    poc_of, regroup, zones_of,
};
use crate::footprint_style::{FootprintConfig, FootprintStyle, StylePlate};
use crate::geometry::PriceScale;

use bar::{BarPaint, draw_bar, draw_poc_dot, draw_zone_mark};
use heat::{HeatScale, heat_scale};
pub use memory::FootprintLod;
use memory::detailed_min_width;
pub use sink::Sink;
use sink::{rect, side_token};

mod bar;
#[cfg(test)]
mod golden_tests;
mod heat;
pub mod memory;
mod sink;
#[cfg(test)]
mod tests;

/// Hard cap of painted cells per frame, the heatmap's own budget: beyond it
/// the layer stops and the legend says "capped" instead of eating the frame.
const CELL_BUDGET: usize = 12_000;

/// Most stacked-zone marks on one screen. Beyond it only the tallest stacks
/// survive and the legend discloses the filter — a mark that always appears
/// has stopped being a signal.
const MAX_ZONE_MARKS: usize = 24;

/// How far above the chart's bottom edge the per-bar delta totals sit —
/// clear of the legend line below them.
const TOTALS_STRIP_OFFSET_Y: f32 = 22.0;

/// Everything one frame of the layer needs, borrowed from the pane's draw.
/// Coordinates are the window's points; [`build_layer`] fills [`Self::sink`].
pub struct LayerFrame<'a> {
    pub chart_rect: FlowRect,
    /// The width at the chart's foot the pane's layout label takes: the legend
    /// line starts after it.
    pub legend_inset: f32,
    pub scale: &'a PriceScale,
    /// Closed ladders, indexed by state-bar index (global slot minus the
    /// venue prefix — prefix candles have no tape and draw no footprint).
    pub footprints: &'a [BarFootprint],
    /// Global slot of state bar 0 (= the venue prefix length).
    pub first_state_slot: usize,
    /// Visible global slots `[start, end)`.
    pub visible: (usize, usize),
    /// The forming bar's ladder (already throttle-snapshotted) and its slot.
    pub partial: Option<&'a BarFootprint>,
    pub partial_slot: usize,
    pub x_center: &'a dyn Fn(usize) -> f32,
    pub half: f32,
    pub candle_width: f32,
    /// Whether this feed *infers* the aggressor side (MT5 tick rule, replays
    /// of it). A layer whose entire content is buyer-vs-seller carries the
    /// label itself; the status bar's note is not enough here.
    pub side_inferred: bool,
    /// Whether the depth map is on underneath. The plate covers it inside the
    /// bars, and a map with holes in it that nothing explains reads as a map
    /// that lost data.
    pub depth_visible: bool,
    /// Device pixels per point, for the one thing that must land on a whole
    /// device pixel (the bevel snap). Handed in, so the builder needs no lookup.
    pub pixels_per_point: f32,
    /// The signal tunables (ratio, min-qty override, stack length, POC and
    /// badge switches).
    pub config: &'a FootprintConfig,
    /// The theme's heat ramp, whose colours are not tokens.
    pub heat: &'a HeatRamp,
    /// The footprint font's budgets under the theme's typography.
    pub text: FootprintText,
    /// The window's fonts, for the few boxes sized by their text.
    pub measure: &'a dyn TextMeasure,
    /// Append the level inputs to the legend (`QUANTICK_FOOTPRINT_DEBUG`).
    pub debug: bool,
    /// The paint list this frame builds.
    pub sink: Sink,
}

/// The layer and its legend as a paint list. `lod` is the pane's sticky level
/// state.
///
/// One frame is three steps, each a value of its own: resolve what the zoom
/// supports ([`LayerPlan`]), fix this frame's display grid and thresholds
/// ([`LayerPass`]), then paint in order — the zone washes under the cells,
/// the bars, the delta strip, and last the [`Legend`] saying what was drawn.
pub fn build_layer(frame: &LayerFrame<'_>, lod: &mut FootprintLod) -> Vec<ScenePrim> {
    let plan = LayerPlan::resolve(frame, lod);
    if plan.level == DetailLevel::Off {
        // Nothing to compute and nothing to draw — but the legend still
        // explains the silence, or an enabled layer reads as broken.
        plan.into_legend(1, Decimal::ZERO, None).draw(frame);
        return frame.sink.take();
    }
    let pass = LayerPass::new(frame, &plan, lod);
    let ladders = pass.regroup_visible();
    let zones_dropped = pass.paint_zone_marks(ladders.zones);
    let heat = pass.heat(lod, &ladders.rows);
    let cells_left = pass.paint_bars(&ladders.rows, heat);
    pass.paint_delta_totals();

    let mut legend = plan.into_legend(pass.k, pass.min_qty, pass.split_hint);
    legend.aggregated_any = ladders.aggregated_any;
    legend.capped = cells_left == 0;
    legend.zones_dropped = zones_dropped;
    legend.draw(frame);
    frame.sink.take()
}

/// What the zoom supports this frame: the capture grid, the level and the
/// style actually drawn after any handover. Resolved once, before anything
/// is measured against a ladder.
struct LayerPlan {
    group: Decimal,
    group_f: f64,
    base_row_px: f32,
    level: DetailLevel,
    style: FootprintStyle,
    /// The `QUANTICK_FOOTPRINT_DEBUG` suffix for the legend, when asked for.
    debug: Option<String>,
}

impl LayerPlan {
    fn resolve(frame: &LayerFrame<'_>, lod: &mut FootprintLod) -> Self {
        let group = frame
            .footprints
            .first()
            .or(frame.partial)
            .map_or(Decimal::ONE, |fp| fp.group());
        let group_f = group.to_f64().unwrap_or(0.01).max(f64::EPSILON);
        // From the scale's own f64 density — never y(0) - y(group), which is
        // f32 rounding noise at index-future prices (see PriceScale::px_per_price).
        let base_row_px = (frame.scale.px_per_price() * group_f) as f32;
        // The zoom this layer answers to, in the units its floors are written in:
        // the candle's own width, stretched by the trader's `detail_scale` (a
        // scale below one asks for detail at narrower candles, which is the same
        // statement as lowering every floor by it).
        let scaled_width = frame.config.scaled_width(frame.candle_width);
        // `auto` is answered before anything is measured: it is a question about
        // the zoom, and every floor below is measured against a concrete style.
        // The chain is walked richest-first and the first link the candle can pay
        // for wins, so one wheel walks three columns → two → a shape.
        let requested = frame.config.style.resolve_auto(|style| {
            scaled_width >= detailed_min_width(style, frame.config) * frame.text.width_scale()
        });
        let scaled = lod.levels.resolve(
            scaled_width,
            base_row_px,
            frame.text.row_floors(frame.config.row_floors()),
            frame.config.compact_entry_width() * frame.text.width_scale(),
            detailed_min_width(requested, frame.config) * frame.text.width_scale(),
        );
        let level = with_poc_floor(scaled, frame.candle_width);
        // A style that cannot pay for itself at this zoom hands over to the one it
        // names, rather than drawing a worse version of itself. The legend says
        // both names — a chart that quietly became a different chart is the same
        // defect as a layer that is on and invisible.
        let style = match requested.fallback() {
            Some(fallback) if level < DetailLevel::Detailed => fallback,
            _ => requested,
        };
        // Published for the next frame's candle layout, which has to run before
        // this one paints.
        lod.drawn_style = Some(style);
        // QUANTICK_FOOTPRINT_DEBUG=1 appends the level inputs to the legend —
        // the boundary bugs so far were all states the eye could not explain
        // from the outside (wedged k, stale group), and the chart telling its
        // own numbers beats a screenshot guessing game.
        let debug = frame.debug.then(|| {
            format!(
                " · [w{:.0} row{:.3} g{} lvl{:?} n{}]",
                frame.candle_width,
                base_row_px,
                group,
                level,
                frame.footprints.len(),
            )
        });
        Self {
            group,
            group_f,
            base_row_px,
            level,
            style,
            debug,
        }
    }

    /// The legend for this plan at display multiple `k`, with no notes yet.
    fn into_legend(self, k: i64, min_qty: Decimal, split_hint: Option<f32>) -> Legend {
        Legend {
            level: self.level,
            style: self.style,
            group: self.group,
            split_hint,
            k,
            min_qty,
            aggregated_any: false,
            capped: false,
            zones_dropped: false,
            debug: self.debug,
        }
    }
}

/// The ladders on screen, each beside its global slot.
fn visible_ladders<'p>(
    frame: &'p LayerFrame<'p>,
) -> impl Iterator<Item = (usize, &'p BarFootprint)> + 'p {
    let (start, end) = frame.visible;
    (start.max(frame.first_state_slot)..end)
        .filter_map(move |slot| {
            let fp = frame.footprints.get(slot - frame.first_state_slot)?;
            Some((slot, fp))
        })
        .chain(
            frame
                .partial
                .filter(|_| frame.partial_slot >= start && frame.partial_slot < end)
                .map(|fp| (frame.partial_slot, fp)),
        )
}

/// The visible ladders on the display grid, carried between the passes.
struct DisplayLadders {
    /// Each drawable ladder's display rows beside its global slot.
    rows: Vec<(usize, BTreeMap<i64, FootprintLevel>)>,
    /// The stacked zones those rows hold, before coalescing.
    zones: Vec<(usize, StackedZone)>,
    /// Whether a cap-coarsened ladder was hidden.
    aggregated_any: bool,
}

/// One painting frame of a layer that draws something: the display grid and
/// the imbalance thresholds fixed for the frame, and the paint passes as
/// methods in the order they land.
struct LayerPass<'p, 'f> {
    frame: &'p LayerFrame<'f>,
    level: DetailLevel,
    style: FootprintStyle,
    /// The display multiple of the capture grid.
    k: i64,
    /// One display row's height in price.
    row_group_f: f64,
    /// The legend's "single rows at N× height", when rows are merged.
    split_hint: Option<f32>,
    ratio: Decimal,
    min_qty: Decimal,
}

impl<'p, 'f> LayerPass<'p, 'f> {
    fn new(frame: &'p LayerFrame<'f>, plan: &LayerPlan, lod: &mut FootprintLod) -> Self {
        // The configured floors: band fineness for the profile, the number-row
        // height for the text levels - the trader's "more, thinner rows".
        let min_row = frame
            .text
            .row_floors(frame.config.row_floors())
            .for_level(plan.level);
        let resolved = lod.levels.resolve_multiple(plan.base_row_px, min_row);
        let split_hint = (plan.level >= DetailLevel::Profile)
            .then(|| height_to_split(resolved, plan.base_row_px, min_row))
            .flatten();
        let k = resolved.unwrap_or(GROUP_SNAP[GROUP_SNAP.len() - 1]);
        let min_qty = match frame.config.imbalance_min_qty {
            Some(pinned) => pinned,
            None => lod.adaptive_floor(frame.footprints.len(), plan.group, || {
                adaptive_min_qty(frame.footprints.iter().rev().take(ADAPTIVE_FLOOR_BARS))
            }),
        };
        Self {
            frame,
            level: plan.level,
            style: plan.style,
            k,
            row_group_f: plan.group_f * k as f64,
            split_hint,
            ratio: frame.config.imbalance_ratio,
            min_qty,
        }
    }

    /// The first walk over the visible ladders: each regrouped onto the
    /// display grid once, with its zones found on the same rows.
    ///
    /// Two passes over the visible ladders, and the split is not an
    /// optimisation: a zone's wash has to land *under* the cells, not over
    /// them. Painted last, it tinted the digits along with their background —
    /// a row that was both POC and inside a zone read at ~3.9:1. The regrouped
    /// rows are carried between the passes rather than folded twice, so the
    /// second pass costs nothing but the walk.
    fn regroup_visible(&self) -> DisplayLadders {
        let (start, end) = self.frame.visible;
        let mut ladders = DisplayLadders {
            rows: Vec::with_capacity(end.saturating_sub(start)),
            zones: Vec::new(),
            aggregated_any: false,
        };
        if self.level >= DetailLevel::Marks {
            for (slot, fp) in visible_ladders(self.frame) {
                if fp.is_aggregated() {
                    // A cap-coarsened ladder lives on a doubled grid; drawing it
                    // with the frame's row geometry would put its rows at the
                    // wrong prices. Hiding it and saying so is the honest v1
                    // (the cap only trips on pathological bars).
                    ladders.aggregated_any = true;
                    continue;
                }
                // Zones and the POC are computed on the display rows the eye
                // compares — the same rows the cells draw.
                let rows = regroup(fp, self.k);
                for zone in zones_of(
                    &rows,
                    self.ratio,
                    self.min_qty,
                    self.frame.config.stacked_count,
                ) {
                    ladders.zones.push((slot, zone));
                }
                ladders.rows.push((slot, rows));
            }
        }
        ladders
    }

    /// The zone washes, under everything else; `true` when the cap dropped some.
    fn paint_zone_marks(&self, zones: Vec<(usize, StackedZone)>) -> bool {
        let (marks, zones_dropped) = coalesce_zones(zones, MAX_ZONE_MARKS);
        for mark in &marks {
            draw_zone_mark(self.frame, mark, self.row_group_f);
        }
        zones_dropped
    }

    /// The heat ramp's cuts: percentiles of the distribution the visible ladders
    /// hold, on the display grid they are drawn on. Read from the maps the pass
    /// above already built rather than folding them a second time — the cache
    /// key moves with the visible window, so during a drag every frame is a
    /// miss, and a second fold there was a full regroup of every visible bar at
    /// frame rate.
    fn heat(
        &self,
        lod: &mut FootprintLod,
        rows: &[(usize, BTreeMap<i64, FootprintLevel>)],
    ) -> Option<HeatScale> {
        if self.style == FootprintStyle::Cluster {
            lod.heat_scale(
                self.frame.visible,
                self.frame.footprints.len(),
                self.k,
                || heat_scale(rows.iter().map(|(_, rows)| rows)),
            )
        } else {
            None
        }
    }

    /// The second walk: every bar's rows, or its POC alone below Profile.
    /// Returns the cell budget left, so the legend can say it ran out.
    fn paint_bars(
        &self,
        rows: &[(usize, BTreeMap<i64, FootprintLevel>)],
        heat: Option<HeatScale>,
    ) -> usize {
        let frame = self.frame;
        let paint = BarPaint {
            frame,
            level: self.level,
            style: self.style,
            row_group: self.row_group_f,
            ratio: self.ratio,
            min_qty: self.min_qty,
            heat,
        };
        let mut cells_left = CELL_BUDGET;
        for (slot, rows) in rows {
            if self.level >= DetailLevel::Profile && cells_left > 0 {
                draw_bar(&paint, rows, (frame.x_center)(*slot), &mut cells_left);
            } else if frame.config.show_poc
                && let Some(poc) = poc_of(rows)
            {
                draw_poc_dot(frame, (frame.x_center)(*slot), poc, self.row_group_f);
            }
        }
        cells_left
    }

    /// The per-bar delta totals strip at the chart's bottom — the reference
    /// charts' footer chips: one signed, side-colored number per bar saying
    /// who won it overall. From Compact up: at Profile widths the chips
    /// would overlap into noise. `bar_delta` is the tested fold.
    ///
    /// Every style, not just the split. Who won the bar is a reading of the
    /// bar, orthogonal to how its rows are drawn; withholding it from the
    /// ladder made that style strictly poorer than its sibling rather than a
    /// different way of seeing the same thing.
    fn paint_delta_totals(&self) {
        let frame = self.frame;
        if self.level < DetailLevel::Compact || !frame.config.show_delta_totals {
            return;
        }
        for (slot, fp) in visible_ladders(self.frame) {
            let delta = bar_delta(fp);
            let Some(text) = fmt_delta(delta) else {
                continue;
            };
            let side = if delta > Decimal::ZERO {
                Side::Buy
            } else {
                Side::Sell
            };
            let font = (FontRole::Footprint, FontRole::Footprint.reference_size());
            let [width, height] = frame.measure.measure(&text, font.0, font.1);
            let (size_x, size_y) = (width + 6.0, height + 3.0);
            // `Rect::from_center_size`: the box's far corner is its near one plus the size.
            let min_x = (frame.x_center)(slot) - 0.5 * size_x;
            let min_y = frame.chart_rect.bottom - TOTALS_STRIP_OFFSET_Y - 0.5 * size_y;
            frame.sink.fill(
                rect(min_x, min_y, min_x + size_x, min_y + size_y),
                2.0,
                Ink::Token(side_token(side), 0.8),
            );
            frame.sink.text(
                [min_x + 3.0, min_y + 1.5],
                Align::TopLeft,
                text,
                font,
                Token::FootprintTotalInk,
            );
        }
    }
}

/// What the legend line says about this frame: the level and style drawn,
/// the effective row grouping, the imbalance floor, and each honesty note a
/// pass raised along the way. Built by the frame, painted last.
struct Legend {
    level: DetailLevel,
    style: FootprintStyle,
    group: Decimal,
    /// How much taller merged rows must draw to split (`height_to_split`).
    split_hint: Option<f32>,
    k: i64,
    min_qty: Decimal,
    /// A cap-coarsened ladder was hidden.
    aggregated_any: bool,
    /// The cell budget ran out before every row was painted.
    capped: bool,
    /// The zone cap kept only the strongest zones.
    zones_dropped: bool,
    debug: Option<String>,
}

impl Legend {
    fn draw(self, frame: &LayerFrame<'_>) {
        let Self {
            level,
            style,
            group,
            split_hint,
            k,
            min_qty,
            aggregated_any,
            capped,
            zones_dropped,
            debug,
        } = self;
        let text = legend_text(&LegendFacts {
            requested_style: frame.config.style.id(),
            drawn_style: style.id(),
            detailed_legend: style.detailed_legend(),
            level,
            candle_width: frame.candle_width,
            numbers_at_px: frame.config.compact_entry_width() * frame.config.detail_scale,
            rows: group.saturating_mul(Decimal::from(k)),
            split_hint,
            min_qty,
            heat_cells: style == FootprintStyle::Cluster,
            aggregated_any,
            side_inferred: frame.side_inferred,
            plate_over_map: frame.depth_visible && style.plate() == StylePlate::Casing,
            capped,
            zone_cap: zones_dropped.then_some(MAX_ZONE_MARKS),
            debug: debug.as_deref(),
        });
        // Bottom-left: the top-left is the bubbles legend's home, and that panel
        // paints an opaque background *after* this layer — a legend carrying the
        // rows' meaning must not live under someone else's paint.
        let font = (FontRole::ChartLabel, 10.5);
        let [_, height] = frame.measure.measure(&text, font.0, font.1);
        frame.sink.text(
            [
                frame.chart_rect.left + 6.0 + frame.legend_inset,
                frame.chart_rect.bottom - 6.0 - height,
            ],
            Align::TopLeft,
            text,
            font,
            Token::TextMuted,
        );
    }
}
