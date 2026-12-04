//! The canvas's own pan, zoom and double click, anywhere on it. Beside the
//! native tape the draggable divider splits them — which is why the wheel
//! over that lane now zooms the lane, where a hairline once could not say
//! which chart a roll meant: over the candles they move the candles, over the
//! tape its window, its time and the shared price axis, never the other side.
//! Tape only is the tape across the whole canvas.
use eframe::egui;
use quantick_chart_interaction::pane::{CanvasRepeat, WindowClick};
use quantick_orderflow::projection::TapeHorizontalGeometry;
use quantick_orderflow::tape_view::TapeEnd;

use super::{ChartPane, SCROLL_ZOOM_PX};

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
    /// Pan, zoom and the double click. Answers whether a double click landed
    /// on a candle, which asks the window for the chart settings.
    pub(super) fn handle_canvas_gestures(&mut self, ui: &egui::Ui, input: CanvasInput<'_>) -> bool {
        let CanvasInput {
            chart,
            area,
            total,
            primary_free,
            scroll_taken,
        } = input;
        let (tape_only, native_tape) = self.tape_modes();
        // Tape only has no divider to grab: its left edge is the canvas's.
        let divider = self.frame.lane_divider_x.filter(|_| !tape_only);
        let handle = super::lane_rail::lane_handle(self, area);
        let on_divider = |at: egui::Pos2| handle.is_some_and(|rect| rect.x_range().contains(at.x));
        let over_tape = |position: egui::Pos2| {
            native_tape && (tape_only || divider.is_some_and(|x| position.x > x))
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
                i.raw_scroll_delta.y,
                p.any_click(),
            )
        });
        // Over the tape the sideways part of a drag is its time, and only a
        // drag that set off sideways may move it.
        let moves_time = self
            .model
            .tape_drag
            .moves_time(pressed_at, [travel.x, travel.y]);
        let side = |delta: egui::Vec2, tape: bool| {
            if !tape || moves_time {
                delta
            } else {
                egui::vec2(0.0, delta.y)
            }
        };
        // Primary only: the secondary drag is the quick range's
        // (`pane/quick_range.rs`), and the middle button pans below.
        if total > 0
            && primary_free
            && chart.dragged_by(egui::PointerButton::Primary)
            && !chart.interact_pointer_pos().is_some_and(on_divider)
        {
            let tape = press.is_some_and(over_tape);
            self.pan_canvas(side(chart.drag_delta(), tape), total, tape);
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
            let tape = over_tape(press.unwrap_or(position));
            self.pan_canvas(side(delta, tape), total, tape);
            ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing);
        }
        // Not with a tool armed: two placement clicks are two anchors. Only a pair of canvas clicks
        // counts (`DoubleClickGate`): over the tape it returns the tape to live; on an overlay's
        // line it opens that line; on a candle the Candles settings, the view kept; on open canvas,
        // the divider or a drawing live at the candles' zoom with the last price centred, and the
        // third click there zooms in too; already live, the double click zooms in itself
        // (`Model::live_centre`). The tape follows the same rule on its own side.
        let mut open_settings = false;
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
            let tape = at.is_some_and(over_tape);
            // The lane divider is a handle, as it is for the drag above:
            // grabbing it twice is neither a candle nor open canvas.
            let canvas = at
                .filter(|at| !tape && overlay.is_none() && !on_divider(*at))
                .and_then(|at| self.hit_test().canvas_hit(at));
            open_settings = repeat.opens_chart_settings(canvas);
            navigate(
                self,
                quantick_chart_interaction::pane::Intent::ReturnToLive {
                    tape,
                    tape_live: self
                        .orderflow
                        .as_ref()
                        .is_some_and(|t| t.tape_end().is_live()),
                    overlay,
                    canvas,
                    repeat: Some(repeat),
                },
            );
        }
        if chart.hovered() && !scroll_taken && scroll.abs() > 0.0 {
            // Scroll up (positive) zooms in.
            let factor = 2.0_f32.powf(scroll / SCROLL_ZOOM_PX);
            // Any lane past the divider takes the wheel: the ordinary lane the
            // native tape leaves when switched off zooms its window too.
            let over_lane = |at: egui::Pos2| divider.is_some_and(|x| at.x > x);
            let tape = tape_only || chart.hover_pos().is_some_and(over_lane);
            navigate(
                self,
                quantick_chart_interaction::pane::Intent::Zoom {
                    factor,
                    tape: tape && self.orderflow.is_some(),
                },
            );
        }
        open_settings
    }

    /// Whether the pane has the time axis `tape` names: the candles' always,
    /// the tape's only where its strip is laid out past the lane divider.
    /// The one rule the strip's double-click and `chart.time_axis.reset` share.
    pub(crate) fn has_time_axis(&self, tape: bool) -> bool {
        !tape || (self.orderflow.is_some() && self.frame.lane_time_strip.is_some())
    }

    /// A time axis back where it opened: the candles' spacing, or the tape's
    /// window onto its setting. The strip's double-click and the named call
    /// both land here; `false`, and nothing moves, on a pane without that axis.
    pub(crate) fn reset_time_axis(&mut self, tape: bool) -> bool {
        if !self.has_time_axis(tape) {
            return false;
        }
        match self.orderflow.as_mut().filter(|_| tape) {
            Some(orderflow) => orderflow.reset_live_lane_window(),
            None => self.model.viewport.reset_zoom(),
        }
        true
    }

    /// Back to live with the last price centred — `zoom_in`, the candles twice
    /// as wide — as the canvas's double and triple click do; `false`, and
    /// nothing moves, in tape only, where those clicks land on the tape.
    pub(crate) fn live_centre(&mut self, zoom_in: bool) -> bool {
        !self.tape_modes().0 && self.model.live_centre(zoom_in)
    }

    /// Up and down pans the shared price axis wherever the drag is; sideways
    /// it pans the candles, or over the tape the tape's own time: rightward
    /// reveals older prints.
    fn pan_canvas(&mut self, delta: egui::Vec2, total: usize, tape: bool) {
        let height = self.frame.chart_height;
        let span_px = self
            .frame
            .chart_area
            .zip(self.frame.lane_divider_x)
            .zip(self.orderflow.as_ref())
            .map(|((chart, divider), orderflow)| {
                TapeHorizontalGeometry::resolve(
                    chart.right() - divider,
                    height,
                    &orderflow.cached_config().bubbles,
                )
                .span_px
            });
        navigate(
            self,
            quantick_chart_interaction::pane::Intent::Pan {
                delta: [delta.x, delta.y],
                total,
                tape,
                span_px,
                height,
                auto: self.frame.auto_range,
            },
        );
    }
}

/// Execute the navigation effects on the established feature owners.
pub(super) fn navigate(pane: &mut ChartPane, intent: quantick_chart_interaction::pane::Intent) {
    use crate::indicator_worker::SlotId;
    use quantick_chart_interaction::pane::{Effect, update};
    use quantick_chart_interaction::pane_axis::ScaleTarget;
    for effect in update(&mut pane.model, intent) {
        match effect {
            Effect::PanPrice {
                delta_px,
                height,
                auto,
            } => pane.price_view.pan_pixels(delta_px, height, auto),
            Effect::PanTape { delta_px, span_px } => {
                if let Some(tape) = pane.orderflow.as_mut() {
                    tape.pan_tape(delta_px, span_px);
                }
            }
            Effect::ZoomTape(factor) => {
                if let Some(tape) = pane.orderflow.as_mut() {
                    tape.zoom_live_lane(factor);
                }
            }
            Effect::TapeLive => {
                if let Some(tape) = pane.orderflow.as_mut() {
                    tape.set_tape_end(TapeEnd::Live);
                }
            }
            Effect::OpenIndicatorSettings(slot) => pane.model.pending_settings = Some(slot),
            Effect::Scale {
                target: ScaleTarget::Price,
                action,
            } => pane.price_view.apply_scale(action),
            Effect::Scale {
                target: ScaleTarget::Indicator(slot),
                action,
            } => {
                if let Some(view) = pane.indicators.view_mut(SlotId(slot)) {
                    view.scale.apply_scale(action);
                }
            }
            Effect::ResizeTape { delta, width } => {
                if let Some(tape) = pane.orderflow.as_mut() {
                    tape.resize_live_lane(delta, width);
                }
            }
            Effect::IndicatorSizing { slot, sizing } => {
                if let Some(view) = pane
                    .indicators
                    .view_mut(crate::indicator_worker::SlotId(slot))
                {
                    view.sizing = sizing.into();
                }
            }
            Effect::Menu(_) => unreachable!("navigation adapter receives only gesture intents"),
        }
    }
}
