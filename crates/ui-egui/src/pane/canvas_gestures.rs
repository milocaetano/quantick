//! The canvas's own pan, zoom and double click, anywhere on it. Beside the
//! native tape the draggable divider splits them — which is why the wheel
//! over that lane now zooms the lane, where a hairline once could not say
//! which chart a roll meant: over the candles they move the candles, over the
//! tape its window, its time and the shared price axis, never the other side.
//! Tape only is the tape across the whole canvas.
use eframe::egui;
use quantick_chart_interaction::pane::{CanvasRepeat, Intent, WindowClick};
use quantick_orderflow::LaneSide;
use quantick_orderflow::projection::TapeHorizontalGeometry;
use quantick_session::pane_core::PaneHand;

use super::ChartPane;
use crate::scene_painter::{EguiRect as _, flow_rect};

/// What the canvas gestures read from this frame's input pass.
pub(super) struct CanvasInput<'r> {
    pub(super) chart: &'r egui::Response,
    pub(super) area: egui::Rect,
    pub(super) total: usize,
    /// No armed tool, drawing or paper line holds the primary button.
    pub(super) primary_free: bool,
    /// The paper ruler spent this frame's wheel: one roll, one meaning.
    pub(super) scroll_taken: bool,
}

impl ChartPane {
    /// Tell the pane what the trader's hand does on it. A floating chart or widget,
    /// its layout strip, and the two buttons in its corners, are places of their own, no dialog.
    pub(super) fn take_the_hand(&mut self, ui: &egui::Ui, area: egui::Rect) {
        let ctx = ui.ctx();
        let mark = |layer: egui::Id| layer.with("chart");
        let here = ui.layer_id().id;
        ctx.data_mut(|data| data.insert_temp(mark(here), true));
        let chrome = ["layout_foot", "layout_button", "pane_corner"]
            .map(|name| egui::Id::unique((name, self.id)));
        let elsewhere = |id: egui::Id| {
            let chart = ctx.data(|data| data.get_temp::<bool>(mark(id)).is_some());
            id != here && (chart || chrome.contains(&id) || crate::widget_surfaces::is_window(id))
        };
        let on_pane = |at: Option<egui::Pos2>| {
            let at = at.filter(|at| area.contains(*at))?;
            let layer = ctx.layer_id_at(at)?.id;
            (!elsewhere(layer)).then_some(layer)
        };
        let (press, now, wheel) = ui.input(|i| {
            // Any release clears the press origin, even with another button down.
            let press = i.pointer.press_origin().or(i.pointer.latest_pos());
            let wheel = crate::widgets::raw_scroll_delta(i) != egui::Vec2::ZERO;
            let press = press.filter(|_| i.pointer.any_down());
            (press, i.time, wheel || i.zoom_delta() != 1.0)
        });
        // Cards the pane itself lays over its canvas; any other layer is a dialog.
        let legend = egui::Id::unique(("indicator_legend", self.id));
        let own = |id| {
            id == here
                || id == legend
                || id == egui::Id::unique(quantick_ui_model::lock_strip::CARD_AREA)
        };
        let dialog = on_pane(ctx.pointer_latest_pos()).is_some_and(|layer| !own(layer));
        let focus = ctx.memory(egui::Memory::focused);
        let field = focus.filter(|id| egui::TextEdit::load_state(ctx, *id).is_some());
        let typing = (field.and_then(|id| ctx.read_response(id)))
            .is_some_and(|field| area.intersects(field.rect) && !elsewhere(field.layer_id.id));
        let menu = egui::Popup::is_any_open(ctx)
            && ctx.memory(|memory| {
                let layers = memory.areas().visible_layer_ids();
                let mut menus = layers.iter().filter(|l| l.order == egui::Order::Foreground);
                menus.any(|l| memory.area_rect(l.id).is_some_and(|r| r.intersects(area)))
            });
        let hand = PaneHand {
            held: on_pane(press).is_some(),
            busy: (wheel && ui.rect_contains_pointer(area)) || dialog || typing || menu,
            now,
        };
        if self.core.take_hand(hand) {
            ctx.request_repaint();
        }
    }

    /// Pan, zoom and the double click; a double click on a candle asks the
    /// window for the chart settings through the pane model.
    pub(super) fn handle_canvas_gestures(&mut self, ui: &egui::Ui, input: CanvasInput<'_>) {
        let CanvasInput {
            chart,
            area,
            total,
            primary_free,
            scroll_taken,
        } = input;
        let (_, native_tape) = self.tape_modes();
        let handle = super::lane_rail::lane_handle(self, area);
        let on_divider = |at: egui::Pos2| handle.is_some_and(|rect| rect.x_range().contains(at.x));
        // The wheel and the double click act on any lane; a drag only on the
        // native tape, the one with a time of its own to pan.
        // A press that egui gave the canvas from a pixel off it is on the side it is nearest.
        let sides = self.frame.sides;
        let candles = self.frame.chart_area.map(|chart| flow_rect(chart.egui()));
        let over_lane = |at: egui::Pos2| {
            let at = area.clamp(at).into();
            candles.and_then(|chart| sides.side_at(chart, at)) == Some(LaneSide::Tape)
        };
        let (press, pressed_at, travel, middle_down, delta, scroll, any_click) = ui.input(|i| {
            let p = &i.pointer;
            let travel = p.latest_pos().zip(p.press_origin());
            (
                p.press_origin(),
                p.press_start_time(),
                travel.map_or(egui::Vec2::ZERO, |(now, from)| now - from),
                p.middle_down(),
                p.delta(),
                crate::widgets::raw_scroll_delta(i).y,
                p.any_click(),
            )
        });
        let moves_time =
            [false, true].map(|tape| (self.model).drag_moves_time(pressed_at, travel.into(), tape));
        let pan = |pane: &mut Self, mut delta: egui::Vec2, lane: bool| {
            let tape = native_tape && lane;
            delta.x *= f32::from(moves_time[usize::from(tape)]);
            pane.pan_canvas(delta, total, [tape, lane]);
        };
        // Primary only: the secondary drag is the quick range's
        // (`pane/quick_range.rs`), and the middle button pans below.
        if total > 0
            && primary_free
            && chart.dragged_by(egui::PointerButton::Primary)
            && !chart.interact_pointer_pos().is_some_and(on_divider)
        {
            pan(self, chart.drag_delta(), press.is_some_and(over_lane));
        }
        // The middle button pans always, mid-placement included: a trader who
        // drops one end of a trend line must be able to go find the other.
        // Like the primary drag, it pans the side it was pressed on.
        let hover = chart
            .hover_pos()
            .filter(|position| area.contains(*position) && !on_divider(*position));
        if total > 0
            && middle_down
            && let Some(position) = hover
        {
            pan(self, delta, over_lane(press.unwrap_or(position)));
            ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing);
        }
        // Not with a tool armed: two placement clicks are two anchors. Only a pair of canvas clicks
        // counts (`DoubleClickGate`); what each means, on the candles' side or the tape's, is
        // `Intent::ReturnToLive`'s.
        let on_canvas = chart.clicked() && primary_free;
        let repeat = CanvasRepeat::of(chart.double_clicked(), chart.triple_clicked());
        let click = WindowClick::of(any_click, on_canvas, repeat);
        let pass = ui.ctx().cumulative_pass_nr();
        if let Some(repeat) = self.model.double_click.observe(pass, click) {
            // The triple zooms where its double centred: no target read off the view it moved.
            let at = chart
                .interact_pointer_pos()
                .filter(|_| repeat == CanvasRepeat::Double);
            let overlay = at
                .and_then(|position| self.hit_test().overlay_plot_at(position))
                .map(|slot| slot.0);
            let tape = at.is_some_and(over_lane);
            // The lane divider is a handle, as it is for the drag above:
            // grabbing it twice is neither a candle nor open canvas.
            let canvas = at
                .filter(|at| !tape && overlay.is_none() && !on_divider(*at))
                .and_then(|at| self.hit_test().canvas_hit(at));
            self.core.navigate(Intent::ReturnToLive {
                tape,
                tape_live: self
                    .orderflow
                    .as_ref()
                    .is_some_and(|t| t.tape_end().is_live()),
                overlay,
                canvas,
                repeat: Some(repeat),
            });
        }
        if chart.hovered() && !scroll_taken && scroll.abs() > 0.0 {
            // Scroll up (positive) zooms in.
            let factor = quantick_chart_interaction::pane_axis::wheel_zoom(scroll);
            let tape = chart.hover_pos().is_some_and(over_lane);
            self.core.navigate(Intent::Zoom {
                factor,
                tape: tape && self.orderflow.is_some(),
            });
        }
    }

    /// Whether the pane has the time axis `tape` names: the candles' always,
    /// the tape's only where its strip is laid out past the lane divider.
    /// The one rule the strip's double-click and `chart.time_axis.reset` share.
    pub(crate) fn has_time_axis(&self, tape: bool) -> bool {
        !tape || (self.orderflow.is_some() && self.frame.lane_time_strip.is_some())
    }

    /// Up and down pans the pressed side's price axis; sideways, the candles or the
    /// tape's own time: rightward reveals older prints.
    fn pan_canvas(&mut self, delta: egui::Vec2, total: usize, [tape, tape_price]: [bool; 2]) {
        let side = if tape_price {
            LaneSide::Tape
        } else {
            LaneSide::Trail
        };
        let chart = self.frame.chart_area.map(|chart| flow_rect(chart.egui()));
        let height = chart.map_or(self.frame.chart_height, |chart| {
            self.frame.sides.rect(chart, side).height()
        });
        let span_px = self
            .frame
            .chart_area
            .zip(self.frame.lane_divider_x)
            .zip(self.orderflow.as_ref())
            .map(|((chart, divider), orderflow)| {
                TapeHorizontalGeometry::resolve(
                    chart.right - divider,
                    height,
                    &orderflow.cached_config().bubbles,
                )
                .span_px
            });
        self.core.navigate(Intent::Pan {
            delta: [delta.x, delta.y],
            total,
            tape,
            tape_price,
            span_px,
            height,
            auto: self.frame.auto_range,
        });
    }
}
