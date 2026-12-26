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
use quantick_chart::bar_progress::BarProgressReading;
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
    pub chart_rect: egui::Rect,
    pub axis_x: f32,
    pub scale: &'a PriceScale,
    pub bar: &'a quantick_engine::Bar,
    /// The forming bar's progress, printed under the price; `None` while off.
    pub progress: Option<BarProgressReading>,
    pub style: &'a ChartStyle,
}
pub(in crate::pane) struct CrosshairPass<'a> {
    pub painter: &'a egui::Painter,
    pub chart_rect: egui::Rect,
    pub axis_x: f32,
    pub scale: &'a PriceScale,
    pub pointer: Option<egui::Pos2>,
    pub armed: bool,
}
pub(in crate::pane) struct PointerPass<'a> {
    pub painter: &'a egui::Painter,
    pub compass: &'a PointerCompass,
    pub axis_x: f32,
    pub time_strip: egui::Rect,
    pub divider_x: Option<f32>,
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
    let (palette, surface) = (theme::axes(ctx), theme::get(ctx));
    let axis = price_axis(p.chart_rect, p.axis_x, p.scale);
    let measure = FontMeasure(ctx, &palette);
    let (candles, theme) = (&p.style.candles, &surface.resolved);
    let prims = scene::last_price(&axis, p.bar, p.progress, candles, theme, &measure);
    // A countdown changes with no print: ask for the frame its text turns on,
    // at most a quarter second away so a fast replay's clock keeps up.
    if !prims.is_empty()
        && let Some(ms) = p.progress.and_then(|reading| reading.repaint_after_ms())
    {
        ctx.request_repaint_after(std::time::Duration::from_millis(ms.unsigned_abs()));
    }
    blit(p.painter, &palette, &prims);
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
    let prims = scene::crosshair(&axis, [pos.x, pos.y], axes, surface, &measure);
    blit(p.painter, &palette, &prims);
}
fn pointer(p: &mut PointerPass<'_>) {
    let PointerPass {
        painter,
        compass,
        axis_x,
        time_strip,
        divider_x,
        tz,
    } = *p;

    let palette = theme::axes(painter.ctx());
    let measure = FontMeasure(painter.ctx(), &palette);
    if compass.price {
        let readout = &compass.readout;
        let prims = compass_scene::price_mark(axis_x, readout, &palette.resolved, &measure);
        blit(painter, &palette, &prims);
    }
    if compass.time {
        let (history_strip, _) = split_time_strip(time_strip, divider_x);
        let strip = flow_rect(history_strip);
        if let Some(layer) = compass_scene::time_mark(strip, &compass.readout, tz, &measure) {
            scene_painter::paint_layers(painter, &[layer]);
        }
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
    /// The pointer's chip, as wide as its own text this frame.
    pub chip: Option<quantick_chart::price_tag::TimeChip>,
    pub style: &'a ChartStyle,
    pub tz: TzOffset,
    pub candles_right: f32,
    pub viewport: &'a crate::viewport::Viewport,
    pub series: quantick_drawings::gesture::PaneSeriesRead<'a>,
    /// Where the book starts on the candles, while that is on screen.
    pub book: Option<quantick_chart::flow_scene::uncovered::BookStart>,
    /// Where "+ columns" begins, which the labels stand left of.
    pub reserved_from: Option<f32>,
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
            chip: self.chip,
            style: self.style,
            pixels_per_point: ctx.pixels_per_point(),
            candles_right: self.candles_right,
            book: self.book,
            tz: self.tz,
            reserved_from: self.reserved_from,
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
    pub newest: Option<&'a quantick_engine::Bar>,
    pub last_price_visible: bool,
    pub progress: Option<BarProgressReading>,
    pub style: &'a ChartStyle,
}
impl AxisMarksPass<'_> {
    pub fn paint(&self, registry: &super::RenderRegistry) {
        self.draw_drawing_axis_tags();
        if self.last_price_visible
            && let Some(bar) = self.newest
        {
            registry.last_price(&mut LastPricePass {
                painter: self.painter,
                chart_rect: self.chart_rect,
                axis_x: self.axis_x,
                scale: self.scale,
                bar,
                progress: self.progress,
                style: self.style,
            });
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
