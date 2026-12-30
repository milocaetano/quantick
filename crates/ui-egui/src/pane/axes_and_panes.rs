//! The gestures on the axes and on the indicator panes, and the free functions they share.
//!
//! One grammar: an axis zooms its axis, a pane's body pans the scale its gutter scales, and the
//! later egui claim wins the overlap, so arms register in this order and after the chart body. Two
//! arms of [`ChartPane::handle_navigation`] plus the `pane_*_gesture` and `axis_zoom_gesture`
//! helpers only they call.

use eframe::egui;

use crate::indicators::{pane_disclosure_rect, pane_divider_rect, pane_header_rect};
use crate::plot_area::PlotAreas;
use crate::scene_painter::{FontMeasure, flow_rect};
use quantick_chart::price_view::{AxisDragStep, AxisHand, PriceView};
use quantick_chart::{flow_geometry::FlowRect, indicator_views::MIN_PANE_HEIGHT_PX};
use quantick_chart_interaction::pane_menu::Entry;
use quantick_ui_model::pane_menu::{price_axis_entries, time_axis_entries};

use super::{ChartPane, PaneChrome, primary_button::on_scaled_plot};
use quantick_chart_interaction::pane::{Intent, MenuIntent};
use quantick_chart_interaction::pane_axis::{AxisGesture, IndicatorGesture, ScaleTarget};
use quantick_orderflow::LaneSide;
use quantick_session::pane_stack::TabPane as _;

/// The divider along a pane's top edge, as a resize handle. The band it opens is the pane *below*
/// it: drag up and that pane grows into the chart, drag down and it gives the room back. Double
/// click hands the pane back to the automatic layout, the same escape the price axis and every
/// pane's own scale offer. The band crosses the whole `chart`, but past the candles it is dead:
/// it takes the press from the chart and resizes nothing.
///
/// Returns the divider intent for pane `index`, or `None` if the divider was untouched this frame.
fn pane_divider_gesture(
    ui: &egui::Ui,
    id: egui::Id,
    index: u64,
    slot: &crate::indicators::PaneSlot,
    chart: egui::Rect,
) -> Option<Intent> {
    let band = pane_divider_rect(chart, slot.rect.top());
    let handle = ui.interact(band, id, egui::Sense::click_and_drag());
    let hand = ui.input(|input| input.pointer.press_origin().or(input.pointer.latest_pos()));
    hand.filter(|at| slot.rect.x_range().contains(at.x))?;
    let handle = handle.on_hover_and_drag_cursor(egui::CursorIcon::ResizeVertical);
    let reset = handle.double_clicked();
    // Dragging the top edge upwards makes the band below it taller. The floor is not applied
    // here: `PaneSizing::desired` owns it, so a drag and the automatic layout cannot disagree
    // about how short a pane may be.
    let delta = handle.drag_delta().y;
    (reset || delta != 0.0).then_some(Intent::Indicator(IndicatorGesture::Divider {
        slot: index,
        reset,
        delta,
        height: slot.rect.height(),
    }))
}

/// The gesture that pans a pane's own scale: press inside the pane and drag up or down, as a press
/// on the candles drags price. Separate from [`axis_zoom_gesture`] because they are different verbs
/// on the same axis (the gutter *scales* it, the body *moves* it), and a pane whose body did
/// nothing left the axis reachable only from the gutter at the far side of the chart.
///
/// `auto` is the range the last frame fitted; without one there is nothing to take manual control
/// *from*, and only the reset stays available. `primary_free` is false while the primary button
/// belongs to something else (a drawing tool placing an object, or a drawing being dragged); the
/// wheel and the axis still answer, since an armed tool takes the *button*, not the pane (audit
/// S2).
///
/// First of what it answers is what the drag (x) and the wheel (y) owe the *chart*: a pane is a
/// band of the candles' time axis. The caller sums it, since each stacked pane would otherwise
/// move the shared viewport by its own copy of the same drag.
fn pane_pan_gesture(
    ui: &egui::Ui,
    id: egui::Id,
    body: egui::Rect,
    slot: u64,
    auto: Option<(f64, f64)>,
    primary_free: bool,
) -> (egui::Vec2, egui::Response, Intent) {
    let response = ui.interact(body, id, egui::Sense::click_and_drag());
    // The secondary drag is the quick range's (`pane/quick_range.rs`), here
    // as on the candles: it measures the pane, it does not pan it.
    let dragged = response.dragged() && !response.dragged_by(egui::PointerButton::Secondary);
    if primary_free && !ui.input(|input| input.pointer.secondary_down()) {
        if dragged {
            ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing);
        } else if response.hovered() {
            ui.ctx().set_cursor_icon(egui::CursorIcon::Grab);
        }
    }
    let pan_x = f32::from(primary_free && dragged) * response.drag_delta().x;
    let time = egui::vec2(pan_x, wheel_over(ui, &response));
    let intent = Intent::Axis(AxisGesture::PaneBody {
        slot,
        reset: response.double_clicked(),
        primary_free,
        drag: [0.0, f32::from(dragged) * response.drag_delta().y],
        height: body.height(),
        auto,
        total: 0,
        scroll: 0.0,
    });
    (time, response, intent)
}

/// The wheel's vertical travel while the pointer rests on `band`, in egui's scroll units.
fn wheel_over(ui: &egui::Ui, band: &egui::Response) -> f32 {
    f32::from(band.hovered()) * ui.input(|input| crate::widgets::raw_scroll_delta(input).y)
}

/// The gesture that scales a vertical axis, wherever its numbers live: drag up to compress the
/// span, down to expand, scroll to zoom, double-click to hand the axis back to auto-fit. One
/// implementation for the price gutter and every indicator pane's, so a new band that wants an axis
/// (a volume profile, the tape) registers it rather than copying it and no two axes drift apart in
/// feel.
///
/// `auto` is the range the last frame fitted; `None` means nothing is computed to scale yet, and
/// only the reset stays available.
///
/// `flip_span` is the price gutter's privilege: an expanding drag past that many flip spans turns
/// the chart upside down ([`PriceView::drag_zoom_against`]) and the drag's sense mirrors with it.
/// Indicator gutters and a gutter with "Flip on drag" off pass `None`. The wheel never flips.
///
/// Returns the band's response, so the price gutter can hang its context menu off the region the
/// gesture owns, beside the intent that scales `target`; `inverted` is whether it is upside down.
fn axis_zoom_gesture(
    ui: &egui::Ui,
    id: egui::Id,
    band: egui::Rect,
    target: ScaleTarget,
    auto: Option<(f64, f64)>,
    inverted: bool,
    flip_span: Option<f64>,
) -> (egui::Response, Intent) {
    let response = (ui.interact(band, id, egui::Sense::click_and_drag()))
        .on_hover_and_drag_cursor(egui::CursorIcon::ResizeVertical);
    let intent = Intent::Axis(AxisGesture::Scale {
        target,
        reset: response.double_clicked(),
        drag: f32::from(response.dragged_by(egui::PointerButton::Primary))
            * response.drag_delta().y,
        scroll: wheel_over(ui, &response),
        auto,
        flip_span,
        inverted,
    });
    (response, intent)
}

/// The price axis's arrows and pan, decided by [`PriceView::drag_axis`]: the pointer read off its
/// `band`, the cursor, and the painted answer a release would give. The pane ends at `wall`;
/// `taken` is a press an order tag or a paper line claimed first.
fn price_axis_drag(
    view: &mut PriceView,
    ui: &egui::Ui,
    band: &egui::Response,
    (gutter, wall): (FlowRect, f32),
    taken: bool,
) -> AxisDragStep {
    // Held, the drag has Esc before any armed order or selection hears it.
    let escape = view.is_axis_held() && crate::popup::take_escape(ui.ctx(), band.id);
    let (down, double_clicked) = (band.is_pointer_button_down_on(), band.double_clicked());
    let clicked = band.interact_pointer_pos().filter(|_| band.clicked());
    let edge = egui::pos2(gutter.right - 0.5, f32::midpoint(gutter.top, gutter.bottom));
    let split = super::canvas_split::split_reach(ui.ctx(), edge);
    let hand = ui.input(|input| {
        let pointer = &input.pointer;
        let press = (pointer.press_origin().filter(|_| down).or(clicked))
            .filter(|_| pointer.primary_pressed());
        AxisHand {
            press: press.map(Into::into),
            taken,
            at: pointer.latest_pos().map(Into::into),
            over: band.hovered(),
            down,
            released: pointer.primary_released(),
            double_clicked,
            escape,
            split,
        }
    });
    let step = view.drag_axis(hand, gutter, wall);
    if step.arrow.is_some() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::None);
    }
    let (ctx, palette) = (ui.ctx(), crate::theme::axes(ui.ctx()));
    let prims = view.axis_drag_preview(step, gutter, &FontMeasure(ctx, &palette));
    // Over the chart, which paints after its gestures.
    let layer = ctx.layer_painter(egui::LayerId::new(egui::Order::Tooltip, band.id));
    crate::scene_painter::paint(&layer, egui::Pos2::ZERO, &prims, &palette);
    step
}

/// A shown jump-to-live chip's click, the candles' or the `tape`'s: the hand alone over it,
/// no painted crosshair chasing it on the strip.
fn live_chip(pane: &mut ChartPane, ui: &egui::Ui, chip: Option<egui::Rect>, tape: bool) {
    let Some(chip) = chip else { return };
    let chip = ui.interact(
        chip,
        pane.interaction_id(if tape { "tape_to_live" } else { "jump_to_live" }),
        egui::Sense::click(),
    );
    if chip.hovered() {
        pane.hover_pos = None;
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    if chip.clicked() {
        pane.core.navigate(Intent::ReturnToLive {
            tape,
            tape_live: false,
            overlay: None,
            canvas: None,
            repeat: None,
        });
    }
}

/// One time strip, the candles' (`tape: false`) or the tape's: drag or scroll
/// zooms its axis, a double-click resets it, and the pointer carries one mark
/// — the resize arrow over it, the crosshair while the primary button holds it,
/// the painted crosshair standing down while the pointer is on the strip.
fn time_strip(
    pane: &mut ChartPane,
    ui: &egui::Ui,
    rect: egui::Rect,
    id: egui::Id,
    tape: bool,
) -> egui::Response {
    use quantick_chart_interaction::pane_axis::{StripCursor, time_strip_cursor};
    let strip = ui.interact(rect, id, egui::Sense::click_and_drag());
    let held = strip.is_pointer_button_down_on() && ui.input(|i| i.pointer.primary_down());
    let over = strip.hovered() || (held && strip.contains_pointer());
    if let Some(cursor) = time_strip_cursor(over, held, pane.hover_pos.is_some()) {
        ui.ctx().set_cursor_icon(match cursor {
            StripCursor::Resize => egui::CursorIcon::ResizeHorizontal,
            StripCursor::Crosshair => egui::CursorIcon::Crosshair,
        });
    }
    if over {
        pane.hover_pos = None;
    }
    let (drag, scroll) = (strip.drag_delta().x, wheel_over(ui, &strip));
    if strip.double_clicked() {
        pane.reset_time_axis(tape);
    }
    pane.core
        .navigate(Intent::Axis(AxisGesture::Time { drag, scroll, tape }));
    strip
}

fn price_zoom(
    pane: &ChartPane,
    ui: &egui::Ui,
    id: &'static str,
    band: egui::Rect,
    side: LaneSide,
) -> (egui::Response, Intent) {
    let (auto, view) = (pane.frame.auto_range, pane.price_view_of(side));
    let target = ScaleTarget::Price {
        tape: side == LaneSide::Tape,
    };
    let flip = view.drag_flip_span(auto, pane.frame.flip_span);
    axis_zoom_gesture(
        ui,
        pane.interaction_id(id),
        band,
        target,
        auto,
        view.is_inverted(),
        flip,
    )
}

/// The gestures on the frame around the candles: the lane divider, the time strip and its
/// jump-to-live chip, the lane's own strip, and the price gutter with its menu. One arm of
/// [`ChartPane::handle_navigation`], registered after the chart body so each handle takes the
/// drag that would otherwise pan behind it.
pub(super) fn handle_axis_gestures(
    pane: &mut ChartPane,
    ui: &egui::Ui,
    areas: &PlotAreas,
    chrome: &mut PaneChrome<'_>,
    paper_held: bool,
) {
    let side = pane.axis_side();
    let trail =
        (areas.trail_band()).map(|band| price_zoom(pane, ui, "trail_price_nav", band, side));

    // Bottom time strip: drag or scroll to zoom. The segment under the
    // lane zooms the lane's window, the rest zooms the candle spacing —
    // each pane's own time axis, under the pane it belongs to.
    let (history_strip, lane_strip) = pane.split_time_strips(areas);
    let time = time_strip(
        pane,
        ui,
        history_strip,
        pane.interaction_id("time_nav"),
        false,
    );
    // The time axis's own menu, the price gutter's twin: what an axis
    // writes is switched from that axis.
    crate::menus::context_menu(&time, |ui| {
        let entries = time_axis_entries(&pane.layer_read(), chrome.capabilities, chrome.style);
        axis_menu(pane, ui, &entries, chrome);
    });
    // Jump-to-live (audit F6): panned into history, the way back is one click at the axis' live
    // end. Registered after the strip gesture so the click is the chip's, not a zoom-drag's.
    live_chip(pane, ui, pane.shown_live_chip(), false);
    // A lane strip exists only where a lane does, so this is flow-pane
    // only by construction — the tape is what draws the segment.
    if let Some(lane_strip) = lane_strip
        && pane.core.orderflow.is_some()
    {
        let id = egui::Id::unique(("lane_time_nav", pane.core.id));
        time_strip(pane, ui, lane_strip, id, true);
    }
    // The tape's way back after its strip, as the candles' above: its double click's path.
    live_chip(pane, ui, super::lane_rail::tape_live_chip(pane), true);
    // After the time strips: the split's grab runs down over them.
    super::lane_rail::lane_divider(pane, ui, areas.plot(), false);

    let rail = super::lane_rail::painted_rail(pane);
    let mut left = areas.grab_left;
    if rail.is_some_and(|(_, handle)| ui.rect_contains_pointer(handle)) {
        left = areas.price_gutter.left(); // A folded tape's handle keeps its press.
    }
    let band = areas.price_gutter.with_min_x(left);
    let (price_gutter, intent) = price_zoom(pane, ui, "price_nav", band, side);
    let wall = pane.frame.plot_area.map_or(f32::NAN, |area| area.right);
    let at = (flow_rect(areas.price_gutter), wall);
    let view = pane.core.price_view_mut(side);
    // Both columns are one hand: a press off the outer gutter is never its arrow's.
    let band = match &trail {
        Some((column, _)) => price_gutter.union(column.clone()),
        None => price_gutter.clone(),
    };
    let step = price_axis_drag(view, ui, &band, at, paper_held);
    if step.scales {
        if let Some((_, intent)) = trail {
            pane.core.navigate(intent);
        }
        pane.core.navigate(intent);
    }
    if let Some((press, by)) = step.pan {
        ui.ctx().set_cursor_icon(egui::CursorIcon::Default);
        let tape = pane.side_at(areas.plot().clamp(press.into())) == Some(LaneSide::Tape);
        pane.pan_canvas(by.into(), pane.slots(), [tape && pane.tape_modes().1, tape]);
    }
    // The menu row's own command, so the drag and the double click write as it does.
    if let Some(on) = step.set_open {
        let id = quantick_stores::pane_setting::PRICE_AXIS.id.to_owned();
        pane.apply_menu_intent(MenuIntent::SetPaneSwitch { id, on }, chrome);
    }
    if (band.interact_pointer_pos()).is_some_and(|at| on_scaled_plot(areas, at)) {
        return; // The chart's menu opens there.
    }
    price_menu(pane, &band, side, chrome);
}

/// The price axis's own menu: about the scale and what is written on it, the compass's price
/// half included, not the canvas (the layer menu stays the canvas's right-click).
fn price_menu(
    pane: &mut ChartPane,
    gutter: &egui::Response,
    side: LaneSide,
    chrome: &mut PaneChrome<'_>,
) {
    crate::menus::context_menu(gutter, |ui| {
        let entries = price_axis_entries(
            &pane.layer_read(),
            chrome.capabilities,
            chrome.style,
            chrome.price_tag.on,
            pane.price_view_of(side),
            chrome.paper.lock_mark_menu(),
        );
        axis_menu(pane, ui, &entries, chrome);
    });
}

/// One axis's own menu, drawn and applied like the canvas menu's.
fn axis_menu(
    pane: &mut ChartPane,
    ui: &mut egui::Ui,
    entries: &[Entry],
    chrome: &mut PaneChrome<'_>,
) {
    #[cfg(test)]
    pane.context_menu.layer_menu_rects.clear();
    let intents = super::menu_renderer::render(
        ui,
        &mut pane.context_menu,
        &mut pane.core.model,
        entries,
        None,
    );
    pane.apply_menu_intents(intents, chrome);
}

/// The indicator panes' own handles: the gutter zoom, the body pan, the disclosure, the header,
/// and the dividers between them. One arm of [`ChartPane::handle_navigation`], registered last
/// so the later claim wins every overlap with the pan that covers the band.
pub(super) fn handle_indicator_pane_gestures(
    pane: &mut ChartPane,
    ui: &egui::Ui,
    areas: &PlotAreas,
    chrome: &mut PaneChrome<'_>,
    primary_free: bool,
) {
    let total = pane.slots();
    // The same gesture, once per pane, over the gutter band beside it. Keyed by slot *and* pane
    // id: slots are allocated per pane, so a split's two charts can hold the same slot number
    // and a slot-only id would make one pane's axis answer for the other's. Every handle's
    // intent is collected in registration order and sent through the one navigate sink below.
    let pane_id = pane.core.id;
    let mut time = egui::Vec2::ZERO;
    let mut intents = Vec::new();
    for ((view, gutter), body) in pane
        .core
        .indicators
        .visible_panes()
        .zip(&areas.pane_gutters)
        .zip(&areas.indicator_panes)
    {
        let slot = view.slot.0;
        // Indicator gutters pass no flip span: a pane's values have no upside down.
        let (_, scale) = axis_zoom_gesture(
            ui,
            egui::Id::unique(("pane_price_nav", pane_id, view.slot)),
            *gutter,
            ScaleTarget::Indicator(slot),
            view.last_auto,
            view.scale.is_inverted(),
            None,
        );
        intents.push(scale);
        if !body.collapsed {
            // The body moves the scale the gutter scales. Registered after the gutter so the
            // two never fight over a pixel: egui gives an overlap to the later claim.
            let (gesture, response, pan) = pane_pan_gesture(
                ui,
                egui::Id::unique(("pane_pan", pane_id, view.slot)),
                body.rect,
                slot,
                view.last_auto,
                primary_free,
            );
            intents.push(pan);
            time += gesture;
            if let Some(enabled) = crate::indicator_guide::menu(&response, view.mouse_vertical_line)
            {
                intents.push(Intent::Indicator(IndicatorGesture::Guide { slot, enabled }));
            }
        }
        // The disclosure, in both directions: a control that only opens is half a control, so
        // the square that brings a pane back also puts it away. Registered last, like the body
        // after the gutter, so this corner beats the pan that covers the band.
        let disclosure = ui.interact(
            pane_disclosure_rect(body.rect, body.collapsed),
            egui::Id::unique(("pane_disclosure", pane_id, view.slot)),
            egui::Sense::click(),
        );
        let disclosure = disclosure.on_hover_cursor(egui::CursorIcon::PointingHand);
        // The pane's own handle into its settings when open: the header row. Registered after
        // the pan so it takes the double click the body would spend resetting the scale.
        if !body.collapsed {
            let header = ui.interact(
                pane_header_rect(body.rect, body.collapsed, body.header_height),
                egui::Id::unique(("pane_header", pane_id, view.slot)),
                egui::Sense::click(),
            );
            let header = header.on_hover_cursor(egui::CursorIcon::PointingHand);
            if header.double_clicked() {
                intents.push(Intent::Indicator(IndicatorGesture::Settings(slot)));
            }
        }
        intents.push(Intent::Indicator(IndicatorGesture::Disclosure {
            slot,
            clicked: disclosure.clicked(),
            double_clicked: disclosure.double_clicked(),
            collapsed: body.collapsed,
            minimum_height: MIN_PANE_HEIGHT_PX,
        }));
    }
    // Time, once, whichever pane the pointer was over: the panes share the candles' x axis, so
    // a sideways drag or scroll there must move the same viewport the candles do. On a tape-only
    // pane that viewport waits for them, so nothing here may move it.
    if !pane.tape_modes().0 {
        intents.push(Intent::Axis(AxisGesture::PaneBody {
            slot: 0,
            reset: false,
            primary_free: true,
            drag: [time.x, 0.0],
            height: 0.0,
            auto: None,
            total,
            scroll: f32::from(!chrome.paper.consumed_scroll()) * time.y,
        }));
    }
    // The dividers last of all: registered after every pane body so the grab band takes the
    // drag that would otherwise pan the pane behind it, as the canvas split's divider is
    // registered after both its panes.
    for (view, slot) in pane
        .core
        .indicators
        .visible_panes()
        .zip(&areas.indicator_panes)
    {
        let id = egui::Id::unique(("pane_divider", pane_id, view.slot));
        let trail = areas.side_rect(LaneSide::Trail);
        intents.extend(pane_divider_gesture(ui, id, view.slot.0, slot, trail));
    }
    (intents.into_iter()).for_each(|intent| pane.core.navigate(intent));
}
