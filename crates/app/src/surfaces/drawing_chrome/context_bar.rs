//! The selected object's context bar.
//!
//! This is what a selection raises — one row of icons, where the object is,
//! for the handful of things a trader does with their eye on the chart.
//! Everything else stayed behind the gear. The bar re-uses
//! [`super::apply_actions`] verbatim, so lock, delete, hide and the undo
//! coalescing have one implementation and cannot drift between the two hosts.

use eframe::egui;

use super::{Chrome, DrawingChromeAsk, DrawingEnv, InspectorActions};
use crate::drawings::{self, egui_rect, pos, px, px_rect};
use quantick_drawings::bar_placement as placement;
use quantick_drawings::context_bar::{BarFacts, BarPress, capabilities};
use quantick_drawings::position_edit::PositionAsk;
use quantick_ui_model::drawing_chrome::ask_position_default;
use quantick_ui_model::drawing_chrome::bar_dismissal::{BarTarget, Press, PressOn};

/// The bar's own state: the widget's, plus the rectangle a test reads back.
#[derive(Default)]
pub(crate) struct ContextBarState {
    pub bar: drawings::context_bar::ContextBar,
    #[cfg(test)]
    pub last_drawn_rect: Option<egui::Rect>,
}

/// [`placement::bounds`], in egui's types.
pub(crate) fn bounds(chart: egui::Rect, right_limit: f32, size: egui::Vec2) -> egui::Rect {
    egui_rect(placement::bounds(
        px_rect(chart),
        right_limit,
        px(size.to_pos2()),
    ))
}

/// [`placement::avoid_panels`], in egui's types.
fn avoid_panels(
    position: egui::Pos2,
    size: egui::Vec2,
    reachable: egui::Rect,
    panels: [Option<egui::Rect>; 2],
    object: Option<egui::Rect>,
) -> egui::Pos2 {
    let (size, reachable) = (px(size.to_pos2()), px_rect(reachable));
    let panels = panels.map(|panel| panel.map(px_rect));
    pos(placement::avoid_panels(
        px(position),
        size,
        reachable,
        panels,
        object.map(px_rect),
    ))
}

/// Draw this frame.
pub(crate) fn draw(
    chrome: &mut Chrome,
    ctx: &egui::Context,
    env: &DrawingEnv<'_>,
) -> DrawingChromeAsk {
    let mut ask = DrawingChromeAsk::default();
    let selection = env.selected_index();
    let changed = chrome.view.bar.bar.note_selection(selection);
    chrome.emit(super::Intent::SelectionChanged { changed });
    let input = GestureInput::read(ctx);
    // Decided once per press, before the dismissal drops the rect it reads.
    let bar = &mut chrome.view.bar.bar;
    let on_bar = bar.owns_press(input.origin, input.layer)
        || (input.layer).is_some_and(|layer| layer.id == alert_area(env.facts.pane_id));
    // Dismissed by a press elsewhere or a lost focus, until the object is
    // pressed again or another is selected.
    let dismissed = input.dismisses(&mut chrome.view.bar.bar, env, on_bar);
    let Some(selected) = env.selected.as_ref() else {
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
    // Stepped even while dismissed, so a reopened bar sees settled state.
    let suppressed = input.suppresses(&mut chrome.view.bar.bar, on_bar);
    if dismissed {
        return ask;
    }
    // An armed tool means the trader is drawing, not editing: the opaque bar
    // would eat the click that places the next object. A stroke's bar under
    // the pencil stays, clear of the stroke ([`Tool::clears_context_bar`]).
    // The manager (or an open Alerts surface) owns the pointer until it closes;
    // the bar keeps its parked position.
    let clears = env.armed_tool.clears_context_bar(selected.drawing.tool);
    if clears || chrome.manager_open() || chrome.surface_over {
        return ask;
    }
    // Suppressed means suppressed: nothing below this line runs, so the bar
    // cannot measure a world the gesture that suppressed it is still moving.
    // That is the rule the drag gestures already learned.
    if suppressed {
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
    let inspector = (chrome.shared.open && !chrome.shared.pinned)
        .then(|| ctx.memory(|memory| memory.area_rect(egui::Id::new(super::INSPECTOR_AREA_ID))))
        .flatten();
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

    if bar_ask.reset_position {
        chrome.view.bar.bar.state.clear_manual();
    } else if bar_ask.drag_delta != quantick_drawings::Px::default() {
        let parked = px(placement.position + pos(bar_ask.drag_delta).to_vec2());
        chrome.view.bar.bar.state.set_manual(parked);
    }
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

/// The raw input that decides whether the bar stands down this frame.
///
/// Which gestures hide the bar is decided here, once, from the raw input —
/// not at each of the six call sites that could move the world. A *click*
/// never suppresses: it is how the trader reaches the bar. Only a decided
/// drag does, and only when it began outside the bar, so dragging the grip
/// does not hide what is being dragged.
///
/// Note what is deliberately absent: the market moving. A drawing carried
/// along by the auto-scroll carries the bar with it, smoothly — suppressing
/// that would blink the bar all session on a live tape.
struct GestureInput {
    now_ms: u64,
    dragging: bool,
    /// Where and when the current press began — or a press released in the
    /// same frame, which leaves egui's press origin empty.
    origin: Option<(egui::Pos2, f64)>,
    /// The layer the press landed on — the chart's own notion of chrome.
    layer: Option<egui::LayerId>,
    zoomed: bool,
    screen: egui::Rect,
    focused: bool,
}

impl GestureInput {
    fn read(ctx: &egui::Context) -> Self {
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
        Self {
            now_ms,
            dragging,
            origin,
            layer: origin.and_then(|(origin, _)| ctx.layer_id_at(origin)),
            zoomed,
            screen,
            focused,
        }
    }

    /// Step the bar's dismissal with this frame's press and focus, answering
    /// whether it stands dismissed.
    fn dismisses(
        &self,
        bar: &mut drawings::context_bar::ContextBar,
        env: &DrawingEnv<'_>,
        on_bar: bool,
    ) -> bool {
        let target = (env.selected.as_ref()).map(|selected| BarTarget {
            tab_id: env.facts.tab,
            pane_id: env.facts.pane_id,
            drawing_id: selected.drawing.id.0,
        });
        let press = self
            .origin
            .zip(env.selected_index())
            .map(|((origin, started), selected)| {
                let in_bounds = self
                    .layer
                    .is_some_and(|layer| layer.order == egui::Order::Background)
                    && env
                        .facts
                        .chart_area
                        .is_some_and(|chart| chart.contains(origin))
                    && env.selected_bbox.is_some_and(|bbox| bbox.contains(origin));
                Press {
                    started,
                    on: PressOn::classify(on_bar, env.facts.press_pick, selected, in_bounds),
                }
            });
        bar.step_dismissal(target, self.focused, press)
    }

    /// Step the bar's suppression state with this frame's input, and answer
    /// whether the bar is suppressed now.
    ///
    /// `on_bar` is [`drawings::context_bar::ContextBar::owns_press`], decided
    /// once per press, not against this frame's rect — a grip drag moves the
    /// bar, and the moved rect would leave the origin behind and suppress the
    /// very gesture moving it.
    fn suppresses(&self, bar: &mut drawings::context_bar::ContextBar, on_bar: bool) -> bool {
        if self.dragging && !on_bar {
            bar.suppress_gesture();
        } else if !self.dragging {
            bar.state.release_gesture();
        }
        if self.zoomed {
            bar.suppress_transient(self.now_ms);
        }
        bar.note_screen(self.screen, self.now_ms);
        bar.state.suppressed(self.now_ms)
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
        // The live lane is off limits to the bar however it got where it is:
        // that strip is where the price the trader is reading is being
        // formed, and `place` has kept clear of it since it was written. A
        // parked bar is placed by a different rule, not held to a different
        // one.
        let right_limit = env.facts.candles_right.unwrap_or(chart.right());
        let reachable = bounds(chart, right_limit, size);
        let position = match bar.state.manual().map(pos) {
            // Repair for drawing, never overwrite — the rule the properties
            // popup already follows, for the same reason. A bar parked out
            // near the right edge of a wide pane must stay reachable when the
            // canvas is split and that pane is half as wide, and the repair
            // leaves the parked point alone, so widening the pane gives it
            // back. (A fresh drag is a fresh decision and does replace it,
            // measured from where the bar is actually drawn — dragging from a
            // point the window is not at would make it jump on the first
            // pixel.)
            //
            // The clamp is against the pane the *selection* lives on, which
            // is what makes a bar parked over one chart of a split come back
            // inside the other one rather than hovering over its neighbour.
            Some(parked) => parked,
            None => drawings::context_bar::place(chart, right_limit, bbox, size),
        };
        // Both answers go through the same repair, so "clear of the live
        // lane" is a property of the bar and not of the branch that placed
        // it. `place` keeps clear of the lane on every path but its last one
        // — the fallback for an object that covers the pane end to end,
        // which clamps against the pane's own right edge — and that path is
        // reachable with a full-height profile on a narrow split. It also
        // keeps the popover bound below honest, which is derived from where
        // the bar ends up.
        // Automatic legend repair must keep the entire action footprint off
        // the drawing too; a manually parked bar keeps the trader's choice.
        let object = bar.state.manual().is_none().then_some(bbox);
        let position = avoid_panels(
            position,
            size,
            reachable,
            [env.facts.legends, inspector],
            object,
        );
        // What the popovers are clamped into: the same rectangle *without*
        // the bar's width floor, but never narrower than the bar that was
        // actually drawn.
        //
        // The floor exists so a history area narrower than the bar still has
        // somewhere to put one — `place` makes the same call — and it is the
        // bar's reason, not the palette's: a palette can be pushed left, so
        // nothing buys it the right to sit on the forming column. But when
        // the floor did have to push the bar into the lane, a bound that
        // stopped short of it would leave the palette hanging off nothing,
        // which is the failure the placement rule spends its effort on.
        let popover_bounds = egui::Rect::from_min_max(
            chart.min,
            egui::pos2(
                right_limit.min(chart.right()).max(position.x + size.x),
                chart.bottom(),
            ),
        );
        Self {
            position,
            popover_bounds,
        }
    }
}
