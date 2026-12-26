//! Axis contributions: each builds its paint list headlessly in
//! `quantick_chart::axis_scene` and hands it to the scene painter, with the
//! axis palette supplying the fonts.
use super::super::{PointerCompass, PriceAxisClaims};
use super::{Contribution, Package};
use crate::{
    chart::PriceScale,
    plot_area::split_time_strip,
    scene_painter::{self, FontMeasure, flow_rect, premultiplied},
    style::ChartStyle,
    theme::{self, Palette},
};
use eframe::egui;
use quantick_appearance::FontRole;
use quantick_appearance::scene::{ScenePrim, TextMeasure as _};
use quantick_chart::axis_scene::{self as scene, AxisLevel, GridLook, PriceAxis};
use quantick_chart::pointer_compass as compass_scene;
use quantick_chart::time_marks::{self, BarAt, TimeMark};
use quantick_engine::civil::TzOffset;
pub(super) const PACKAGE: Package = Package {
    layers: &[
        quantick_layers::ChartLayer::Grid,
        quantick_layers::ChartLayer::TimeGrid,
        quantick_layers::ChartLayer::LastPrice,
        quantick_layers::ChartLayer::Crosshair,
        quantick_layers::ChartLayer::PointerPrice,
        quantick_layers::ChartLayer::PointerTime,
    ],
    contributions: &[
        Contribution::Grid(grid),
        Contribution::LastPrice(last_price),
        Contribution::Crosshair(crosshair),
        Contribution::Pointer(pointer),
    ],
};
pub(in crate::pane) struct GridPass<'a, 'b> {
    pub painter: &'a egui::Painter,
    pub chart_rect: egui::Rect,
    pub axis_x: f32,
    pub scale: &'a PriceScale,
    pub claims: &'a PriceAxisClaims<'b>,
    pub style: &'a ChartStyle,
    /// An order-flow pane, whose grid never snaps.
    pub flow: bool,
    /// Where the time labels stand this frame; empty while the time grid is off.
    pub time_grid_xs: &'a [f32],
}
pub(in crate::pane) struct LastPricePass<'a> {
    pub painter: &'a egui::Painter,
    pub last: &'a scene::LastPrice,
}
pub(in crate::pane) struct CrosshairPass<'a> {
    pub painter: &'a egui::Painter,
    pub chart_rect: egui::Rect,
    pub axis_x: f32,
    pub scale: &'a PriceScale,
    pub pointer: Option<egui::Pos2>,
    pub armed: bool,
    /// An order label under the hand reads its own price where the tag would stand.
    pub priced: bool,
}
pub(in crate::pane) struct PointerPass<'a> {
    pub painter: &'a egui::Painter,
    pub compass: &'a PointerCompass,
    pub axis_x: f32,
    /// The candles' own part of the time row.
    pub time_strip: quantick_chart::flow_geometry::FlowRect,
    pub tz: TzOffset,
}

/// Paint `prims` with the axis palette, which supplies their fonts.
fn blit(painter: &egui::Painter, palette: &Palette, prims: &[ScenePrim]) {
    scene_painter::paint(painter, egui::Pos2::ZERO, prims, palette);
}

fn price_axis(chart_rect: egui::Rect, axis_x: f32, scale: &PriceScale) -> PriceAxis<'_> {
    PriceAxis {
        chart: flow_rect(chart_rect),
        axis_x,
        scale,
    }
}

fn grid(p: &mut GridPass<'_, '_>) {
    let ctx = p.painter.ctx();
    let palette = theme::axes(ctx);
    let look = GridLook {
        style: p.style,
        flow: p.flow,
        time_grid_xs: p.time_grid_xs,
        pixels_per_point: ctx.pixels_per_point(),
    };
    let axis = price_axis(p.chart_rect, p.axis_x, p.scale);
    let claims = p.claims.heights();
    let measure = FontMeasure(ctx, &palette);
    let prims = scene::grid(&axis, &look, &palette.resolved, claims, &measure);
    blit(p.painter, &palette, &prims);
}
fn last_price(p: &mut LastPricePass<'_>) {
    let ctx = p.painter.ctx();
    // A countdown changes with no print: ask for the frame its text turns on,
    // at most a quarter second away so a fast replay's clock keeps up.
    if let Some(ms) = p.last.repaint_after_ms {
        ctx.request_repaint_after(std::time::Duration::from_millis(ms.unsigned_abs()));
    }
    blit(p.painter, &theme::axes(ctx), &p.last.prims);
}
fn crosshair(p: &mut CrosshairPass<'_>) {
    let (true, Some(pos)) = (p.armed, p.pointer) else {
        return;
    };
    let ctx = p.painter.ctx();
    let (palette, surface) = (theme::axes(ctx), theme::get(ctx));
    let axis = price_axis(p.chart_rect, p.axis_x, p.scale);
    let measure = FontMeasure(ctx, &palette);
    let (axes, surface) = (&palette.resolved, &surface.resolved);
    let prims = scene::crosshair(&axis, ([pos.x, pos.y], p.priced), axes, surface, &measure);
    blit(p.painter, &palette, &prims);
}
fn pointer(p: &mut PointerPass<'_>) {
    let PointerPass {
        painter,
        compass,
        axis_x,
        time_strip,
        tz,
    } = *p;

    let palette = theme::axes(painter.ctx());
    let measure = FontMeasure(painter.ctx(), &palette);
    if compass.price {
        let readout = &compass.readout;
        let prims = compass_scene::price_mark(axis_x, readout, &palette.resolved, &measure);
        blit(painter, &palette, &prims);
    }
    if compass.time
        && let Some(layer) = compass_scene::time_mark(time_strip, &compass.readout, tz, &measure)
    {
        scene_painter::paint_layers(painter, &[layer]);
    }
}

/// One frame's time labels.
pub(in crate::pane) type StripMarks = Vec<TimeMark>;

pub(in crate::pane) struct TimeStripPass<'a> {
    pub painter: &'a egui::Painter,
    pub strip: egui::Rect,
    pub start: usize,
    pub end: usize,
    pub total: usize,
    /// The pointer's chip and the last price's, as wide as they are this frame.
    pub chips: [Option<quantick_chart::price_tag::TimeChip>; 2],
    pub style: &'a ChartStyle,
    pub tz: TzOffset,
    pub candles_right: f32,
    pub viewport: &'a crate::viewport::Viewport,
    pub series: quantick_drawings::gesture::PaneSeriesRead<'a>,
    /// Where the book starts on the candles, while that is on screen.
    pub book: Option<quantick_chart::flow_scene::uncovered::BookStart>,
    /// Where the layout button leaves the row free from.
    pub free_from: f32,
}
impl TimeStripPass<'_> {
    /// The strip's labels this frame, measured in the font they are written in.
    ///
    /// Intraday charts label round instants the way TradingView does
    /// (`quantick_chart::time_marks`): `HH:MM`, the day number where a day
    /// turns, the month and the year where those do. A chart cut at a day or
    /// longer writes its UTC buckets' dates every few bars, as it always has.
    pub fn marks(&self) -> StripMarks {
        if self.end <= self.start {
            return Vec::new();
        }
        let palette = theme::axes(self.painter.ctx());
        let measure = FontMeasure(self.painter.ctx(), &palette);
        let size = scene::time_label_size(&palette.resolved);
        let width_of = |text: &str| measure.measure(text, FontRole::ChartAxis, size)[0];
        let (history_strip, _) = split_time_strip(self.strip, Some(self.candles_right));
        let bars: Vec<BarAt> = (self.start..self.end)
            .filter_map(|slot| {
                let bar = self.series.closed_bar(slot)?;
                let x = self.viewport.x_center(slot, self.candles_right, self.total);
                Some(BarAt {
                    slot,
                    x,
                    open_ms: bar.open_time,
                })
            })
            .collect();
        let seed = self
            .start
            .checked_sub(1)
            .and_then(|slot| self.series.slot_open_time(slot));
        let interval = self.series.spec.spec().time_interval_ms();
        let (span, zoom) = (
            (history_strip.left(), history_strip.right()),
            self.viewport.px_per_bar(),
        );
        time_marks::strip_marks(&bars, seed, interval, self.tz, zoom, span, width_of)
    }

    /// The rule and `marks`' labels, as [`Self::marks`] laid them out.
    pub fn paint(&self, marks: &StripMarks) {
        let ctx = self.painter.ctx();
        let palette = theme::axes(ctx);
        let strip = scene::TimeStrip {
            strip: flow_rect(self.strip),
            marks,
            chips: self.chips,
            style: self.style,
            pixels_per_point: ctx.pixels_per_point(),
            candles_right: self.candles_right,
            book: self.book,
            tz: self.tz,
            free_from: self.free_from,
        };
        let prims = scene::time_strip(&strip, &palette.resolved, &FontMeasure(ctx, &palette));
        blit(self.painter, &palette, &prims);
    }
}

pub(in crate::pane) struct LaneTimeAxisPass<'a> {
    pub painter: &'a egui::Painter,
    pub lane_strip: Option<egui::Rect>,
    pub window_ms: i64,
    pub tape_age: Option<quantick_orderflow::TapeAge>,
    /// The live edge's instant and the zone, when the tape is the whole pane
    /// and its axis labels the tape's own clock.
    pub clock: Option<(
        i64,
        quantick_engine::civil::TzOffset,
        quantick_orderflow::projection::TapeHorizontalGeometry,
    )>,
    /// Where the layout button leaves the strip free from.
    pub free_from: f32,
}
impl LaneTimeAxisPass<'_> {
    pub fn paint(&self) {
        let Some(strip) = self.lane_strip else {
            return;
        };
        let ctx = self.painter.ctx();
        let palette = theme::axes(ctx);
        let lane = scene::LaneAxis {
            strip: flow_rect(strip),
            window_ms: self.window_ms,
            tape_age: self.tape_age,
            clock: self.clock,
            free_from: self.free_from,
        };
        let layer = scene::lane_axis(&lane, &palette.resolved, &FontMeasure(ctx, &palette));
        scene_painter::paint_layers(self.painter, std::slice::from_ref(&layer));
    }
}

pub(in crate::pane) struct AxisMarksPass<'a> {
    pub painter: &'a egui::Painter,
    pub chart_rect: egui::Rect,
    pub axis_x: f32,
    pub scale: &'a PriceScale,
    pub levels: &'a [super::super::PriceAxisLevel],
    pub last: Option<&'a scene::LastPrice>,
}
impl AxisMarksPass<'_> {
    pub fn paint(&self, registry: &super::RenderRegistry) {
        self.draw_drawing_axis_tags();
        if let Some(last) = self.last {
            let painter = self.painter;
            registry.last_price(&mut LastPricePass { painter, last });
        }
    }
    /// The trader's levels on the axis, each in its drawing's own colour.
    fn draw_drawing_axis_tags(&self) {
        let ctx = self.painter.ctx();
        let (palette, surface) = (theme::axes(ctx), theme::get(ctx));
        let levels = self.levels.iter().map(|level| AxisLevel {
            y: level.y,
            price: level.price,
            color: premultiplied(level.color),
        });
        let axis = price_axis(self.chart_rect, self.axis_x, self.scale);
        let measure = FontMeasure(ctx, &palette);
        let prims = scene::level_tags(&axis, levels, &surface.resolved, &measure);
        blit(self.painter, &palette, &prims);
    }
}
