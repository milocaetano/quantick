//! Who has the primary button this frame, decided in the order the frame
//! hands it out: an armed drawing tool first (in `drawing_gestures.rs`), then
//! the paper simulator's lines and aim, then the pointer tool over the
//! drawings and the mirrored marks, and only then the pan.
//!
//! Paper arbitration takes the pointer the frame already read and answers
//! whether paper consumed it. `PaneGestures` then updates local and mirrored
//! drawings in `quantick_drawings::gesture`; navigation receives both answers
//! before pan.
//! The pane-chrome classifier is shared with placement and the gesture owner.

use crate::surfaces::drawing_chrome::DrawingChromeExt as _;
use crate::toolrail::ToolRailExt as _;
use eframe::egui;

use crate::bands::{self, Bands};
use crate::drawings::{Drawings, egui_rect, pos, px};
use crate::indicators::{pane_disclosure_rect, pane_header_rect};
use crate::paper_trading::ChartInput;
use crate::plot_area::PlotAreas;
use crate::toolrail::Tool;

use super::{PaneChrome, SharedPointer};
use quantick_chart_interaction::paper_press::{PanePointer, wheel_travel};
use quantick_drawings::gesture::DrawingProjection;
use quantick_session::trade_scene;
use quantick_ui_model::pane::PANE_DIVIDER_HANDLE_PX;

/// What the paper arbitration reads off the pane: the projection its handles
/// are picked through, the drawings under the pointer, and whether the paper
/// layer is drawn at all this frame.
pub(super) struct PaperArbitration<'a> {
    pub(super) projection: &'a DrawingProjection<'a>,
    pub(super) drawings: &'a Drawings,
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
    /// One arm of [`super::ChartPane::handle_navigation`], called once per
    /// frame with the pointer the frame already read. Returns whether paper
    /// took the gesture, which is what keeps the chart from panning under a
    /// held line.
    pub(super) fn handle(
        &self,
        ui: &egui::Ui,
        chrome: &mut PaneChrome<'_>,
        areas: &PlotAreas,
        bands: &Bands,
        pointer: &SharedPointer,
        tool_armed: bool,
    ) -> bool {
        // Orders are placed at a price, so the scale is the candles' own.
        let drawing_scale = bands[0].scale;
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
        // included (one price axis); tags anchor in `tag_band`.
        let aim_area = areas.chart;
        // Order lines take the pointer before the drawings: they sit higher in
        // the draw stack, and a grabbed stop is operational, not annotational.
        // The flag keeps the chart from panning under a held line; the chrome
        // gate applies at press time only. Escape lives in the app's single
        // escape stack (`handle_drawing_keys`). Only the focused pane offers
        // the gesture: the tab shares one simulator. Not while a drawing tool
        // is armed: the button is handed out once, and a click meant to drop
        // an anchor must not also cancel the order under it.
        let modifiers = ui.input(|input| input.modifiers);
        let press = PanePointer {
            over_floating: over_chrome,
            on_pane_chrome: pointer_position
                .is_some_and(|position| pane_chrome_hit(areas, position)),
            on_lane_handle: pointer_position
                .zip(self.lane_handle)
                .is_some_and(|(position, rect)| rect.x_range().contains(position.x)),
            pointer_tool: chrome.toolrail.tool() == Tool::Pointer,
            shift: modifiers.shift,
            command: modifiers.command,
            alt: modifiers.alt,
        };
        let on_chrome = press.on_chrome();
        // A live quick range (not a raw right button) owns the hand and Shift
        // levels it (`quick_range.rs`): the aim stands down, no press places.
        let range_held = chrome.drawing_chrome.quick_range_read().held();
        let canvas_claimed = press.handle_may_claim()
            && pointer_position.is_some_and(|position| {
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
        // The wheel over the plot, offered to the paper layer first: with an
        // aim up it belongs to the ruler, and the chart's zoom is told in
        // `handle_navigation` to leave that frame's travel alone. Floating
        // controls own their wheel too, just as they own the primary press.
        let paper_scroll = pointer_position
            .filter(|position| !over_chrome && aim_area.contains(*position))
            .map_or(0.0, |_| {
                let delta = ui.input(crate::widgets::raw_scroll_delta);
                wheel_travel(delta.x, delta.y)
            });
        let paper_gesture = if chrome.paper_takes_input && !tool_armed {
            chrome.paper.handle_chart_input(&ChartInput {
                chart: drawing_area,
                aim_area,
                scale: drawing_scale.as_ref(),
                pointer: pointer_position,
                primary_pressed: primary_pressed && !range_held,
                primary_down,
                primary_released,
                modifiers,
                canvas_claimed: canvas_claimed || range_held,
                on_chrome,
                scroll_y: paper_scroll,
                middle_pressed: ui
                    .input(|input| input.pointer.button_pressed(egui::PointerButton::Middle)),
                layer_visible: self.layer_visible,
            })
        } else {
            if chrome.paper_takes_input {
                // A drawing tool owns the hand this frame; a stale cmd
                // preview must not keep painting under it.
                chrome.paper.clear_cmd_preview();
            }
            false
        };
        // A plain chart click outside the picked trade's marks, that no paper
        // line took, drops the ledger's pick, as Escape does.
        let on_pick = |at: egui::Pos2| {
            (self.picked_trade).is_some_and(|marks| trade_scene::on_marks(marks, [at.x, at.y]))
        };
        let clicked = ui.input(|input| input.pointer.primary_clicked())
            && pointer_position
                .is_some_and(|position| aim_area.contains(position) && !on_pick(position));
        let picked = chrome.paper.account().report.chart_pick().is_some();
        if clicked && picked && !paper_gesture && !on_chrome && !tool_armed {
            chrome.paper.account_mut().report.clear_selected_trade();
        }
        // The paper lines announce their grabbability (audit paper M3/M4):
        // drawings get hover cursors in `handle_pointer_tool`, and a draggable stop must not
        // feel deader than an annotation — nor may the entry line's blocked
        // band refuse a pan with no explanation at all.
        // The layer and chrome gates live inside `hover_cursor` itself, next
        // to the frame's other decisions, so a caller cannot forget them.
        let tags = crate::paper_trading::paint_ctx::tag_band(drawing_area, aim_area);
        if chrome.paper_takes_input
            && !tool_armed
            && let Some(position) = pointer_position.filter(|position| aim_area.contains(*position))
            && let Some(scale) = drawing_scale.as_ref()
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

/// Pixels inside a band that belong to the pane's own chrome rather than
/// to its canvas: the collapse chevron, the divider grab band and the layer
/// capsules.
///
/// A drawing gesture never takes them. egui hands an overlapping rect to
/// whoever registers last, and both of those register after the canvas —
/// but the drawing path reads the raw pointer rather than a response, so
/// it has to honour that order itself instead of inheriting it. Without
/// this, arming a tool silently kills the chevron and the pane resize.
pub(super) fn pane_chrome_hit(areas: &PlotAreas, pos: egui::Pos2) -> bool {
    capsule_hit(areas, pos)
        || areas.indicator_panes.iter().any(|slot| {
            pane_disclosure_rect(slot.rect, slot.collapsed).contains(pos)
            // The header opens the pane's settings; like the chevron and
            // the divider, arming a drawing tool must not silently kill it.
            || pane_header_rect(slot.rect, slot.collapsed, slot.header_height).contains(pos)
            || (pos.y - slot.rect.top()).abs() <= PANE_DIVIDER_HANDLE_PX
        })
}
