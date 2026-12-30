//! Who has the primary button this frame, decided in the order the frame
//! hands it out: an armed drawing tool first, then
//! the paper simulator's lines and aim, then the pointer tool over the
//! drawings and the mirrored marks, and only then the pan.
//!
//! Paper answers whether it took the pointer, `PaneGestures` then updates the
//! drawings, and navigation hears both answers before the pan.

use crate::surfaces::drawing_chrome::DrawingChromeExt as _;
use crate::toolrail::ToolRailExt as _;
use eframe::egui;

use crate::bands::{self, Bands};
use crate::chart::PriceScale;
use crate::drawings::{Drawings, egui_rect, pos, px};
use crate::indicators::{pane_disclosure_rect, pane_divider_rect, pane_header_rect};
use crate::paper_trading::{ChartInput, paint_ctx::point};
use crate::plot_area::PlotAreas;
use crate::scene_painter::{EguiRect as _, flow_rect};
use crate::toolrail::Tool;
use quantick_orderflow::LaneSide;

use super::{PaneChrome, SharedPointer};
use quantick_chart::price_tag::is_closed;
use quantick_chart_interaction::paper_press::{PanePointer, wheel_travel};
use quantick_drawings::gesture::DrawingProjection;
use quantick_session::{paper::order_tag_band, trade_scene};

/// What the paper arbitration reads off the pane: the projection its handles
/// are picked through, the drawings under the pointer, and whether the paper
/// layer is drawn at all this frame.
pub(super) struct PaperArbitration<'a> {
    pub(super) projection: &'a DrawingProjection<'a>,
    pub(super) drawings: &'a Drawings,
    /// The scale of the side the hand orders on ([`super::PaneCore::order_side`]).
    pub(super) scale: Option<PriceScale>,
    pub(super) tape: bool,
    /// Where that side's hand may act.
    pub(super) aim_area: egui::Rect,
    pub(super) layer_visible: bool,
    /// The lane divider's grip, or a folded side's rail: chrome, never an aim.
    pub(super) lane_handle: Option<egui::Rect>,
    /// Where the last draw put the picked trade's marks.
    pub(super) picked_trade: Option<[[f32; 2]; 2]>,
}

impl PaperArbitration<'_> {
    /// Who owns the primary button before the drawings are asked: the paper
    /// simulator's grabbed lines, its cancel targets and the cmd-trading aim.
    ///
    /// Returns whether paper took the gesture: the chart then does not pan.
    pub(super) fn handle(
        &self,
        ui: &egui::Ui,
        chrome: &mut PaneChrome<'_>,
        areas: &PlotAreas,
        bands: &Bands,
        pointer: &SharedPointer,
        tool_armed: bool,
    ) -> bool {
        let &SharedPointer {
            position: pointer_position,
            area: drawing_area,
            over_chrome,
            pressed: primary_pressed,
            down: primary_down,
            released: primary_released,
            history_right,
            total,
            ..
        } = pointer;
        let (pointer_position, drawing_area) = (pointer_position.map(pos), egui_rect(drawing_area));
        // The aim, armed click and line grab live on the whole plot, tape lane
        // included; tags anchor in `order_tag_band`, clear of a closed axis's tags.
        let aim_area = self.aim_area;
        let candles = flow_rect(drawing_area);
        let tags = order_tag_band(candles, flow_rect(aim_area), self.scale.as_ref()).egui();
        // Order lines take the pointer before the drawings: they sit higher in
        // the draw stack. Not while a drawing tool is armed: a click meant to
        // drop an anchor must not also cancel the order under it.
        let pressed = (chrome.paper.desk.gesture.entry_press).map(|press| [press.at.x, press.at.y]);
        let hand = super::gesture_input::hand(ui, pressed);
        // A press on chrome stays the chrome's, though the hand left within the frame.
        let places = [pointer_position, hand.pressed_at.map(egui::Pos2::from)];
        let on = |hit: &dyn Fn(egui::Pos2) -> bool| places.into_iter().flatten().any(hit);
        let press = PanePointer {
            over_floating: on(&|at| super::gesture_input::over_chrome(ui, at)),
            on_pane_chrome: on(&|at| pane_chrome_hit(areas, at)),
            on_lane_handle: on(&|at| self.lane_handle.is_some_and(|r| r.x_range().contains(at.x)))
                || super::canvas_split::split_takes_press(ui.ctx()),
            pointer_tool: chrome.toolrail.tool() == Tool::Pointer,
            shift: hand.keys.shift,
            command: hand.keys.command,
            alt: hand.keys.alt,
        };
        let on_chrome = press.on_chrome();
        // A live quick range (not a raw right button) owns the hand and Shift
        // levels it (`quick_range.rs`): the aim stands down, no press places.
        let range_held = chrome.drawing_chrome.quick_range_read().held();
        let canvas_claimed = press.handle_may_claim()
            && on(&|position| {
                bands::band_at(bands, px(position))
                    .filter(|band| band.drawable())
                    .is_some_and(|band| {
                        self.projection
                            .drawing_point_handle_at(
                                self.drawings,
                                px(position),
                                band,
                                history_right,
                                total,
                            )
                            .is_some()
                    })
            });
        let click = quantick_paper::desk::ClickPass {
            pass: ui.ctx().cumulative_pass_nr(),
            pressed_at: hand.pressed_at.map(|at| point(at.into())),
            lost: hand.broken || range_held || !ui.input(|input| input.focused),
            barred: press.over_floating || ui.input(|i| i.pointer.is_decidedly_dragging()),
        };
        // The wheel over the plot: with an aim up it belongs to the ruler, and the
        // chart's zoom leaves it alone. Floating controls own their wheel too.
        let paper_scroll = pointer_position
            .filter(|position| !over_chrome && aim_area.contains(*position))
            .map_or(0.0, |_| {
                let delta = ui.input(crate::widgets::raw_scroll_delta);
                wheel_travel(delta.x, delta.y)
            });
        let paper_gesture = if chrome.paper_takes_input && !tool_armed {
            chrome.paper.handle_chart_input(&ChartInput {
                pane: chrome.side.index(),
                tape: self.tape,
                chart: tags,
                aim_area,
                scale: self.scale.as_ref(),
                pointer: pointer_position,
                primary_pressed: primary_pressed && !range_held,
                primary_down,
                primary_released,
                click,
                modifiers: hand.keys,
                canvas_claimed: canvas_claimed || range_held,
                on_chrome,
                scroll_y: paper_scroll,
                middle_pressed: ui
                    .input(|input| input.pointer.button_pressed(egui::PointerButton::Middle)),
                layer_visible: self.layer_visible,
            })
        } else {
            if chrome.paper_takes_input {
                chrome.paper.stand_down();
            }
            false
        };
        // A plain click off the pick that no paper line took drops it, as Escape does.
        let aim = pointer_position.filter(|at| aim_area.contains(*at) && !paper_gesture);
        let off = aim.is_some_and(|at| trade_scene::off_pick(self.picked_trade, [at.x, at.y]));
        if off && !on_chrome && !tool_armed && ui.input(|input| input.pointer.primary_clicked()) {
            chrome.paper.account_mut().report.clear_selected_trade();
        }
        // The layer and chrome gates live inside `hover_cursor` itself.
        if chrome.paper_takes_input
            && !tool_armed
            && let Some(position) = pointer_position.filter(|position| aim_area.contains(*position))
            && let Some(scale) = self.scale.as_ref()
            && let Some(cursor) = chrome.paper.hover_cursor(position, tags, scale)
        {
            ui.ctx().set_cursor_icon(cursor);
        }
        paper_gesture
    }
}

/// Whether `pos` lands on a layer capsule floating over the chart.
pub(super) fn capsule_hit(areas: &PlotAreas, pos: egui::Pos2) -> bool {
    let mut capsules = areas.capsules.iter().flatten();
    capsules.any(|rect| rect.contains(pos))
}

/// Whether `pos` is on the chart where a price axis takes it, the columns themselves aside.
pub(super) fn on_scaled_plot(areas: &PlotAreas, pos: egui::Pos2) -> bool {
    let trail = areas.trail_band().zip(areas.inner_gutter());
    areas.plot().contains(pos)
        && (pos.x >= areas.grab_left
            || trail.is_some_and(|(band, column)| band.contains(pos) && pos.x < column.left()))
}

/// Where a closed price axis scales from over the plot: its plain clicks are the drawings'.
pub(super) fn beside_closed_axis(areas: &PlotAreas, pos: egui::Pos2) -> bool {
    is_closed(flow_rect(areas.price_gutter))
        && on_scaled_plot(areas, pos)
        && !capsule_hit(areas, pos)
}

/// Pixels inside a band that belong to the pane's own chrome rather than
/// to its canvas: the collapse chevron, the divider grab band, the layer
/// capsules and the part of the plot the price axis takes.
///
/// A drawing gesture never takes them. egui hands an overlapping rect to
/// whoever registers last, and both of those register after the canvas —
/// but the drawing path reads the raw pointer rather than a response, so
/// it has to honour that order itself instead of inheriting it. Without
/// this, arming a tool silently kills the chevron and the pane resize.
pub(super) fn pane_chrome_hit(areas: &PlotAreas, pos: egui::Pos2) -> bool {
    capsule_hit(areas, pos)
        || areas.inner_gutter().is_some_and(|g| g.contains(pos))
        || on_scaled_plot(areas, pos)
        || areas.indicator_panes.iter().any(|slot| {
            pane_disclosure_rect(slot.rect, slot.collapsed).contains(pos)
            // The header opens the pane's settings; like the chevron and
            // the divider, arming a drawing tool must not silently kill it.
            || pane_header_rect(slot.rect, slot.collapsed, slot.header_height).contains(pos)
            // Left of the tape, at any x: no order starts beside the edge.
            || pane_divider_rect(areas.side_rect(LaneSide::Trail), slot.rect.top())
                .contains(pos)
        })
}
