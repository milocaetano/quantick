//! The selected object's context bar.
//!
//! This is what a selection raises — one row of icons, where the object is,
//! for the handful of things a trader does with their eye on the chart.
//! Everything else stayed behind the gear. The bar re-uses
//! [`super::apply_actions`] verbatim, so lock, delete, hide and the undo
//! coalescing have one implementation and cannot drift between the two hosts.

use eframe::egui;

use super::{Chrome, DrawingChromeAsk, DrawingEnv, InspectorActions, gesture_settled};
use crate::drawings::{self, egui_rect, pos, px, px_rect};
use quantick_drawings::bar_placement as placement;
use quantick_drawings::context_bar::{BarFacts, BarPress, capabilities};
use quantick_drawings::position_edit::PositionAsk;
use quantick_ui_model::drawing_chrome::bar_dismissal::BarTarget;
use quantick_ui_model::drawing_chrome::bar_frame::{BarFrame, BarScene, BarSelection, PressLayer};
use quantick_ui_model::drawing_chrome::{ask_pencil_flush, ask_pencil_style, ask_position_default};

/// The bar's own state: the widget's, plus the rectangle a test reads back.
#[derive(Default)]
pub(crate) struct ContextBarState {
    pub bar: drawings::context_bar::ContextBar,
    #[cfg(test)]
    pub last_drawn_rect: Option<egui::Rect>,
}

/// Draw this frame.
pub(crate) fn draw(
    chrome: &mut Chrome,
    ctx: &egui::Context,
    env: &DrawingEnv<'_>,
) -> DrawingChromeAsk {
    let mut ask = DrawingChromeAsk::default();
    let frame = read_frame(ctx, &chrome.view.bar.bar, env.facts.pane_id);
    let scene = scene(env, chrome.manager_open() || chrome.surface_over);
    let show = chrome.view.bar.bar.state.step_frame(&frame, &scene);
    ask_pencil_flush(&mut ask, &mut chrome.view.bar.bar.state, env.presets);
    chrome.emit(super::Intent::SelectionChanged {
        changed: show.selection_changed,
    });
    let Some(selected) = env.selected.as_ref().filter(|_| !show.pencil) else {
        if show.hidden.is_none() {
            ask.merge(pencil_bar(chrome, ctx, env));
        }
        return ask;
    };
    let index = selected.index;
    if env.linked_alerts > 0
        && let Some(bounds) = env.selected_bbox
    {
        let painter = ctx.layer_painter(egui::LayerId::new(
            egui::Order::Foreground,
            egui::Id::new(("drawing_alert_marker", env.facts.pane_id)),
        ));
        painter.text(
            bounds.right_top(),
            egui::Align2::RIGHT_BOTTOM,
            egui_phosphor::regular::BELL,
            egui::FontId::proportional(16.0),
            ctx.style().visuals.selection.stroke.color,
        );
    }
    if show.hidden.is_some() {
        return ask;
    }
    let chart_area = if chrome.view.bar.bar.state.manual().is_none() {
        env.automatic_bar_area.or(env.facts.chart_area)
    } else {
        env.facts.chart_area
    };
    let (Some(mut chart), Some(bbox)) = (chart_area, env.selected_bbox) else {
        return ask;
    };
    // Read the object, never clone it, on the way in: the copy the undo
    // baseline needs is taken in `apply_actions`, only on the frame an edit
    // actually opens a gesture.
    let drawing = selected.drawing;
    let tool = drawing.tool;
    let mut object = BarFacts::of(
        drawing,
        env.armed_tool.draw_again(tool),
        chrome.shared.pinned,
        chrome.shared.delete_confirm,
    );
    let size =
        drawings::context_bar::bar_size(&drawings::context_bar::slots(capabilities(&object)));
    let mut occupied = size;
    if drawing.supports_alert_target() {
        occupied.y += ctx.style().spacing.interact_size.y;
        // Keep the action clear of the chart's bottom annotation line.
        chart.max.y -= ctx.style().spacing.interact_size.y;
    }
    let inspector = inspector_rect(chrome, ctx);
    let placement = Placement::resolve(&chrome.view.bar.bar, env, chart, bbox, occupied, inspector);
    if inspector.is_some_and(|rect| {
        rect.intersects(egui::Rect::from_min_size(placement.position, occupied))
    }) {
        // The open inspector already owns the drawing controls. In a cramped
        // pane keep only the distinct alert action, without moving the parked bar.
        if drawing.supports_alert_target() {
            let style = ctx.style();
            let compact_size = ctx.fonts(|fonts| {
                fonts
                    .layout_no_wrap(
                        "Create alert".into(),
                        egui::TextStyle::Body.resolve(&style),
                        style.visuals.text_color(),
                    )
                    .size()
            }) + egui::vec2(2.0 * style.spacing.button_padding.x, 0.0);
            let compact = Placement::resolve(
                &chrome.view.bar.bar,
                env,
                chart,
                bbox,
                compact_size,
                inspector,
            );
            let compact_rect = egui::Rect::from_min_size(compact.position, compact_size);
            if chart.contains_rect(compact_rect)
                && inspector.is_none_or(|rect| !rect.intersects(compact_rect))
                && env
                    .facts
                    .legends
                    .is_none_or(|rect| !rect.intersects(compact_rect))
            {
                alert_action(ctx, env, compact.position, drawing.id.0, &mut ask);
            }
        }
        return ask;
    }
    let bar_ask = drawings::context_bar::show(
        &mut chrome.view.bar.bar,
        ctx,
        placement.position,
        placement.popover_bounds,
        &mut object,
    );
    if drawing.supports_alert_target() {
        alert_action(
            ctx,
            env,
            placement.position + egui::vec2(0.0, size.y),
            drawing.id.0,
            &mut ask,
        );
    }
    #[cfg(test)]
    {
        chrome.view.bar.last_drawn_rect = chrome.view.bar.bar.last_rect();
    }

    (chrome.view.bar.bar.state).follow_grip(&bar_ask, px(placement.position));
    let actions = InspectorActions::from(&bar_ask);
    if actions.edited {
        // The copy the trader is editing, handed back rather than written
        // through a `&mut` into the pane: the host owns every object every
        // renderer reads.
        let glyph_px = object.glyph_size.map(|size| size.px);
        ask.edited = Some(Box::new(bar_ask.applied_to(
            drawing,
            object.style,
            glyph_px,
        )));
    }
    if bar_ask.pressed(BarPress::OpenSettings) {
        chrome.emit(super::Intent::OpenSettings);
        // Place against the object the way a fresh selection would.
        chrome.emit(super::Intent::SelectionChanged { changed: false });
    }
    if let Some(PositionAsk::Default(action)) = bar_ask.position {
        ask_position_default(&mut ask, env.presets, drawing, action);
    }
    ask.duplicate |= bar_ask.pressed(BarPress::Duplicate);
    if bar_ask.pressed(BarPress::DrawAgain) {
        ask.draw_again = Some(tool);
        ask.merge(chrome.emit(super::Intent::RepeatEndsInline));
    }
    ask.merge(super::apply_actions(chrome, ctx, actions, index, env));
    ask
}

/// The armed pencil's own bar, with nothing selected: the colour and width
/// its next stroke opens with, and its lit pencil to put it down.
fn pencil_bar(chrome: &mut Chrome, ctx: &egui::Context, env: &DrawingEnv<'_>) -> DrawingChromeAsk {
    let mut ask = DrawingChromeAsk::default();
    let (Some(tool), Some(chart)) = (env.armed_tool.pencil_bar(), env.facts.chart_area) else {
        return ask;
    };
    let state = &chrome.view.bar.bar.state;
    let style = state.pencil_style(env.presets.new_drawing(tool).style);
    let mut object = BarFacts::preset(tool, style, env.armed_tool.draw_again(tool));
    let size =
        drawings::context_bar::bar_size(&drawings::context_bar::slots(capabilities(&object)));
    let right_limit = env.facts.candles_right.unwrap_or(chart.right());
    let panels = [env.facts.legends, inspector_rect(chrome, ctx)].map(|panel| panel.map(px_rect));
    let at = state.pencil_position(px_rect(chart), right_limit, px(size.to_pos2()), panels);
    let position = pos(at);
    let bounds = popover_bounds(chart, right_limit, position, size);
    let bar_ask =
        drawings::context_bar::show(&mut chrome.view.bar.bar, ctx, position, bounds, &mut object);
    #[cfg(test)]
    {
        chrome.view.bar.last_drawn_rect = chrome.view.bar.bar.last_rect();
    }
    (chrome.view.bar.bar.state).follow_grip(&bar_ask, px(position));
    let settled = gesture_settled(ctx);
    let state = &mut chrome.view.bar.bar.state;
    ask_pencil_style(&mut ask, state, env.presets, tool, object.style, settled);
    if bar_ask.pressed(BarPress::DrawAgain) {
        ask.draw_again = Some(tool);
    }
    ask
}

/// The floating inspector's rect, which a bar keeps clear of.
fn inspector_rect(chrome: &Chrome, ctx: &egui::Context) -> Option<egui::Rect> {
    (chrome.shared.open && !chrome.shared.pinned)
        .then(|| ctx.memory(|memory| memory.area_rect(egui::Id::new(super::INSPECTOR_AREA_ID))))
        .flatten()
}

/// [`placement::popover_bounds`], in egui's types.
fn popover_bounds(chart: egui::Rect, limit: f32, at: egui::Pos2, size: egui::Vec2) -> egui::Rect {
    egui_rect(placement::popover_bounds(
        px_rect(chart),
        limit,
        px(at),
        px(size.to_pos2()),
    ))
}

fn alert_action(
    ctx: &egui::Context,
    env: &DrawingEnv<'_>,
    position: egui::Pos2,
    drawing_id: u64,
    ask: &mut DrawingChromeAsk,
) {
    egui::Area::new(alert_area(env.facts.pane_id))
        .fixed_pos(position)
        .show(ctx, |ui| {
            if env.linked_alerts > 0 {
                ui.label(format!(
                    "{} {} alerts",
                    egui_phosphor::regular::BELL,
                    env.linked_alerts
                ));
            }
            if ui
                .add(
                    egui::Button::new("Create alert")
                        .small()
                        .selected(env.linked_alerts > 0),
                )
                .clicked()
            {
                let readbacks = ask.readbacks.get_or_insert_with(Default::default);
                readbacks.alert_target =
                    Some(quantick_control_handlers::wire::alerts::DrawingSelector {
                        tab_id: env.facts.tab,
                        pane_id: env.facts.pane_id,
                        drawing_id,
                    });
            }
        });
}

/// The "Create alert" area below the bar: part of the bar for a press.
fn alert_area(pane_id: u64) -> egui::Id {
    egui::Id::new(("drawing_alert", pane_id))
}

/// This frame's raw input, read from egui for [`BarFrame`].
fn read_frame(
    ctx: &egui::Context,
    bar: &drawings::context_bar::ContextBar,
    pane_id: u64,
) -> BarFrame {
    let now_ms = (ctx.input(|input| input.time) * 1000.0) as u64;
    let (dragging, origin, zoomed, screen, focused) = ctx.input(|input| {
        (
            input.pointer.is_decidedly_dragging(),
            (input.pointer.press_origin())
                .zip(input.pointer.press_start_time())
                .or_else(|| {
                    input.events.iter().find_map(|event| match event {
                        egui::Event::PointerButton {
                            pos, pressed: true, ..
                        } => Some((*pos, input.time)),
                        _ => None,
                    })
                }),
            input.raw_scroll_delta.y.abs() > f32::EPSILON
                || (input.zoom_delta() - 1.0).abs() > f32::EPSILON,
            input.screen_rect,
            input.focused,
        )
    });
    let secondary_click = ctx
        .input(|input| (input.pointer.secondary_clicked()).then(|| input.pointer.interact_pos()))
        .flatten()
        .filter(|at| {
            ctx.layer_id_at(*at)
                .is_some_and(|layer| layer.order == egui::Order::Background)
        });
    let layer = origin.and_then(|(origin, _)| ctx.layer_id_at(origin));
    let press_layer = match layer {
        Some(layer) if Some(layer.id) == bar.popover_layer() => PressLayer::Popover,
        Some(layer) if layer.id == alert_area(pane_id) => PressLayer::AlertAction,
        Some(layer) if layer.order == egui::Order::Background => PressLayer::Background,
        _ => PressLayer::Other,
    };
    BarFrame {
        now_ms,
        dragging,
        press: origin.map(|(origin, started)| (px(origin), started)),
        press_layer,
        zoomed,
        screen: px_rect(screen),
        focused,
        secondary_click: secondary_click.map(px),
    }
}

/// What the chart says about the selection, for [`BarFrame`]'s step.
fn scene(env: &DrawingEnv<'_>, covered: bool) -> BarScene {
    BarScene {
        selection: (env.selected.as_ref()).map(|selected| BarSelection {
            index: selected.index,
            tool: selected.drawing.tool,
            target: BarTarget {
                tab_id: env.facts.tab,
                pane_id: env.facts.pane_id,
                drawing_id: selected.drawing.id.0,
            },
        }),
        press_pick: env.facts.press_pick,
        chart_area: env.facts.chart_area.map(px_rect),
        selected_bounds: env.selected_bbox.map(px_rect),
        armed: env.armed_tool,
        covered,
        pane: env.facts.pane_id,
    }
}

/// Where the bar goes this frame, and what its popovers are clamped into.
struct Placement {
    position: egui::Pos2,
    popover_bounds: egui::Rect,
}

impl Placement {
    fn resolve(
        bar: &drawings::context_bar::ContextBar,
        env: &DrawingEnv<'_>,
        chart: egui::Rect,
        bbox: egui::Rect,
        size: egui::Vec2,
        inspector: Option<egui::Rect>,
    ) -> Self {
        let right_limit = env.facts.candles_right.unwrap_or(chart.right());
        let panels = [env.facts.legends, inspector].map(|panel| panel.map(px_rect));
        let (bbox, size_px) = (px_rect(bbox), px(size.to_pos2()));
        let position = pos(placement::resolve(
            bar.state.manual(),
            px_rect(chart),
            right_limit,
            bbox,
            size_px,
            panels,
        ));
        Self {
            position,
            popover_bounds: popover_bounds(chart, right_limit, position, size),
        }
    }
}
