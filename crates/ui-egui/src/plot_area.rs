//! Where the plot's pixels are: a rect in, rects out, no application state. Below
//! the modules that have to agree on them, so none imports the composition root.

use eframe::egui;
use quantick_chart::pane_split::{self, PaneSides};
use quantick_chart::price_tag::is_closed;
use quantick_orderflow::{LaneSide, LiveLaneStyle};
use quantick_ui_model::pane_menu_scene::CORNER_PX;

use crate::scene_painter::{EguiRect, flow_rect};

/// Split the plot area into the candle chart, indicator panes, optional live strip,
/// right price gutter, and bottom time strip so input and rendering share one layout.
#[cfg(test)]
pub fn plot_split(
    area: egui::Rect,
    live_strip_width: f32,
    pane_sizing: &[quantick_chart::indicator_views::PaneSizing],
) -> PlotAreas {
    plot_split_with_metrics(area, live_strip_width, pane_sizing, Default::default())
}

pub fn plot_split_with_metrics(
    plot: egui::Rect,
    live_strip_width: f32,
    pane_sizing: &[quantick_chart::indicator_views::PaneSizing],
    metrics: quantick_appearance::AxisMetrics,
) -> PlotAreas {
    let strip_width = live_strip_width.max(0.0);
    // The gutter fits the widest label (`AxisMetrics`) and ends at the pane's edge.
    let gutter_x = (plot.right() - metrics.gutter).max(plot.left() + 20.0);
    let split_x = (gutter_x - strip_width).max(plot.left() + 20.0);
    let split_y = (plot.bottom() - metrics.strip).max(plot.top() + 20.0);
    // The time axis leaves the pane's corner free, however narrow the gutter.
    let time_x = split_x.min(plot.right() - CORNER_PX).max(plot.left());
    let body = egui::Rect::from_min_max(plot.min, egui::pos2(split_x, split_y));
    let (chart, indicator_panes) =
        crate::indicators::split_panes_with_header(body, pane_sizing, metrics.indicator_header);
    // The gutter is banded exactly like the body it labels: the candles' price
    // scale owns the height of the candles and not a pixel more, so a drag
    // over a pane's numbers can only ever move that pane.
    let band = |top: f32, bottom: f32| {
        egui::Rect::from_min_max(egui::pos2(gutter_x, top), egui::pos2(plot.right(), bottom))
    };
    let pane_gutters = indicator_panes
        .iter()
        .map(|pane| band(pane.rect.top(), pane.rect.bottom()))
        .collect();
    PlotAreas {
        sides: Default::default(),
        chart,
        indicator_panes,
        capsules: [None; 2],
        pane_gutters,
        live_strip: (strip_width > 0.0).then(|| {
            egui::Rect::from_min_max(
                egui::pos2(split_x, plot.top()),
                egui::pos2(gutter_x, split_y),
            )
        }),
        price_gutter: band(plot.top(), chart.bottom()),
        grab_left: gutter_x,
        time_strip: egui::Rect::from_min_max(
            egui::pos2(plot.left(), split_y),
            egui::pos2(time_x, plot.bottom()),
        ),
    }
}

impl PlotAreas {
    /// Give each side its own rectangle under `lane`: the tape full height and
    /// outer gutter; the trail's sub-panes its inner gutter left of the divider.
    pub fn split_sides(&mut self, tape_only: bool, lane: Option<&LiveLaneStyle>) {
        let chart = flow_rect(self.chart);
        self.sides = PaneSides {
            tape_only,
            divider: pane_split::divider(chart, lane),
            gutter_px: self.price_gutter.width(),
            tape_bottom: self.time_strip.top(),
        };
        if let Some(inner) = self.sides.inner_gutter(chart) {
            self.price_gutter.max.y = self.sides.tape_bottom;
            for gutter in &mut self.pane_gutters {
                (gutter.min.x, gutter.max.x) = (inner.left, inner.right);
            }
            for slot in &mut self.indicator_panes {
                slot.rect = slot.rect.with_max_x(slot.rect.right().min(inner.left));
            }
        }
    }

    pub fn side_rect(&self, side: LaneSide) -> egui::Rect {
        self.sides.rect(flow_rect(self.chart), side).egui()
    }
    pub fn side_gutter(&self, side: LaneSide) -> egui::Rect {
        let (chart, outer) = (flow_rect(self.chart), flow_rect(self.price_gutter));
        self.sides.gutter(chart, outer, side).egui()
    }
    pub fn inner_gutter(&self) -> Option<egui::Rect> {
        self.sides
            .inner_gutter(flow_rect(self.chart))
            .map(EguiRect::egui)
    }
    pub fn plot(&self) -> egui::Rect {
        self.sides.plot(flow_rect(self.chart)).egui()
    }
    /// The trail's price column as the hand takes it: closed, as far into its
    /// chart as the outer one reaches, and never past the pane.
    pub fn trail_band(&self) -> Option<egui::Rect> {
        let inner = self.inner_gutter()?;
        let closed = is_closed(flow_rect(self.price_gutter));
        let reach = f32::from(closed) * (self.price_gutter.left() - self.grab_left);
        Some(inner.with_min_x((inner.left() - reach).max(self.chart.left())))
    }
}

/// Split the bottom time strip at the lane's divider.
pub fn split_time_strip(
    strip: egui::Rect,
    divider_x: Option<f32>,
) -> (egui::Rect, Option<egui::Rect>) {
    let (h, l) = pane_split::split_time_strip(flow_rect(strip), divider_x);
    (h.egui(), l.map(|r| r.egui()))
}

/// The interactive regions of the plot, plus the optional live strip.
pub struct PlotAreas {
    /// Each side's own rectangle inside [`Self::chart`] and below it.
    pub sides: PaneSides,
    /// The candle body, with the indicator pane band already taken out of it.
    /// Every consumer — renderer and input handler alike — reads the chart
    /// rect from here, which is what keeps the price scale a drawing is
    /// placed against identical to the one it is hit-tested against.
    pub chart: egui::Rect,
    /// Stacked indicator panes below the candles, top to bottom. Empty when
    /// no pane indicator is visible.
    pub indicator_panes: Vec<crate::indicators::PaneSlot>,
    /// The layer capsules floating over the chart, as last painted.
    pub capsules: [Option<egui::Rect>; 2],
    /// The gutter band beside each pane, in the same order: where that pane's
    /// value labels are drawn and where its own zoom gesture lives.
    pub pane_gutters: Vec<egui::Rect>,
    /// Present only while the strip is shown: between `chart` and `price_gutter`,
    /// or beside a tape on the trail, against the divider (`ChartPane::lay_out`).
    pub live_strip: Option<egui::Rect>,
    pub price_gutter: egui::Rect,
    /// Where the price axis takes the hand from (`PriceView::grab_left`).
    pub grab_left: f32,
    pub time_strip: egui::Rect,
}

#[cfg(test)]
mod tests;
