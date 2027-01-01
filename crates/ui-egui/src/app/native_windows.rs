//! Native viewport adapters over one retained workspace and headless membership.
use super::menu_bar::{MenuCommand, apply_menu_command_on};
use super::{ArrangementHost, GatewayPort as _, QuantickApp, title_bar::TitleBarState};
use eframe::egui;
use quantick_session::{close_queue::*, workspace_menu::WorkspaceCommand};
use quantick_shell_runtime::workspace_runtime::ExitStep;
use quantick_workspace::arrangement::{
    tab_drag::{self, Gesture, Point, Strip},
    windows::{TransferTarget, WindowId},
};
use std::{collections::BTreeMap, time::Instant};
mod control;

#[derive(Default)]
pub(super) struct NativeWindows {
    pub(super) pump: quantick_platform::HiddenRootPump,
    current: WindowId,
    capture_scene: Option<quantick_control_wire::scene::SceneSnapshot>,
    titles: BTreeMap<WindowId, TitleBarState>,
    strips: BTreeMap<WindowId, Strip>,
    positions: BTreeMap<WindowId, Point>,
    placements: BTreeMap<WindowId, quantick_control_wire::workspace::PhysicalPlacement>,
    observed: BTreeMap<WindowId, quantick_control_wire::workspace::NativeObservation>,
    pub(super) gesture: Gesture,
    pointer: Option<Point>,
    released: bool,
    escape: bool,
    final_exit: bool,
    /// The last tick has had no paint after it.
    pub(super) unpainted: bool,
    #[cfg(test)]
    pub(super) exposed_for_test: Option<WindowId>,
}

impl NativeWindows {
    /// Physical desktop pixels are converted only inside the target viewport.
    pub(super) fn request_position(&mut self, window: WindowId, origin: Point) {
        self.positions.insert(window, origin);
    }

    /// The exit every tab settled for: the window closes, and with it the app.
    pub(super) fn exit_when_settled(
        &mut self,
        close: &mut CloseQueue,
        ctx: &egui::Context,
    ) -> bool {
        let settled = close.take_exit();
        if settled {
            self.final_exit = true;
            ctx.send_viewport_cmd_to(egui::ViewportId::ROOT, egui::ViewportCommand::Close);
        }
        settled
    }
}

pub(crate) fn viewport(id: WindowId) -> egui::ViewportId {
    if id == WindowId::ROOT {
        egui::ViewportId::ROOT
    } else {
        egui::ViewportId::from_hash_of(("market_window", id.0))
    }
}

pub(super) fn apply_tab_action(app: &mut QuantickApp, action: Option<crate::tabstrip::TabAction>) {
    if let Some(tab) = app.chrome.title_bar.strip.drag_started {
        if let Ok(drag) = app
            .runtime
            .tabs
            .windows()
            .begin_drag(quantick_workspace::arrangement::TabId(tab))
        {
            app.presentation.native.gesture.begin(drag);
        }
    } else if let Some(action) = action {
        app.apply_tab_action(action);
    }
}

pub(super) fn present(app: &mut QuantickApp, window: WindowId) {
    let previous = app.presentation.native.current;
    if let Err(error) = app.presentation.rebind(&app.runtime, viewport(window)) {
        tracing::error!(target: "quantick::app", schema_version = 1_u8, event_code = "NATIVE_REBIND_REFUSED", window = window.0, ?error, action = "keep_previous_presentation", "a native window could not rebind its workspace view");
        return;
    }
    if let Err(error) = app.runtime.tabs.present_window(window) {
        tracing::error!(target: "quantick::app", schema_version = 1_u8, event_code = "NATIVE_PRESENT_REFUSED", window = window.0, ?error, action = "rebind_previous", "a native window could not be presented");
        if let Err(error) = app.presentation.rebind(&app.runtime, viewport(previous)) {
            tracing::error!(target: "quantick::app", schema_version = 1_u8, event_code = "NATIVE_REBIND_REFUSED", window = previous.0, ?error, action = "keep_current_binding", "the previous native view could not be restored");
        }
        return;
    }
    let native = &mut app.presentation.native;
    if native.current != window {
        native
            .titles
            .insert(native.current, std::mem::take(&mut app.chrome.title_bar));
        app.chrome.title_bar = native.titles.remove(&window).unwrap_or_default();
        native.current = window;
    }
}

/// One tick, painted after or not: what the last one owed when no paint
/// settled it, the sources and workers, then what was asked of the windows.
pub(super) fn tick(app: &mut QuantickApp, ctx: &egui::Context, now: Instant) {
    app.presentation.native.pump.ticked();
    let focused = app.runtime.tabs.windows().focused();
    present(app, focused);
    let hidden = std::mem::replace(&mut app.presentation.native.unpainted, true);
    if hidden {
        app.health.frames.pause();
        super::frame::settle(app, ctx, now);
    }
    super::frame::process(app, ctx, now);
    let live = app.runtime.tabs.windows().windows().iter();
    let windows: Vec<_> = live.map(|window| window.id).collect();
    for window in &windows {
        let native = &mut app.presentation.native;
        let title = if *window == native.current {
            Some(&mut app.chrome.title_bar)
        } else {
            native.titles.get_mut(window)
        };
        if let Some(state) = title.and_then(|title| title.requests.take()) {
            super::title_bar::send_state(ctx, viewport(*window), state);
        }
    }
    // A close met with the exit already settled is the one this app sent.
    let own = app.presentation.native.final_exit;
    let asked = answer_close(app, ctx, WindowId::ROOT, egui::ViewportId::ROOT);
    if asked && app.presentation.native.final_exit {
        hold_exit(app, ctx, own);
    }
    // While nothing paints, no status line watches the connections and no
    // child answers for itself.
    if hidden {
        control::observe_hidden(&mut app.presentation.native, ctx);
        let now_ms = app.active_tab().core.now.wall_ms;
        let (tabs, config) = (&mut app.runtime.tabs, &app.config);
        quantick_shell_runtime::frame_upkeep::observe_connections(tabs, config, now_ms, |_| true);
        for window in windows.into_iter().filter(|id| *id != WindowId::ROOT) {
            if app.runtime.tabs.windows().window(window).is_some() {
                answer_close(app, ctx, window, viewport(window));
            }
        }
    }
}

/// Hold the close, hidden, while the execution plugin has something left to do.
fn hold_exit(app: &mut QuantickApp, ctx: &egui::Context, own: bool) {
    // What is said lands on the main window, the one brought back.
    if app.runtime.tabs.windows().window(WindowId::ROOT).is_some() {
        present(app, WindowId::ROOT);
    }
    let step = app.runtime.exit_step(&app.config, own);
    if step == ExitStep::Leave {
        return;
    }
    let tell = |command| ctx.send_viewport_cmd_to(egui::ViewportId::ROOT, command);
    tell(egui::ViewportCommand::CancelClose);
    tell(egui::ViewportCommand::Visible(step == ExitStep::Show));
    if step == ExitStep::Wait {
        tell(egui::ViewportCommand::Close);
        ctx.request_repaint_after(std::time::Duration::from_millis(50));
    } else {
        tell(egui::ViewportCommand::Minimized(false));
        tell(egui::ViewportCommand::Focus);
        app.presentation.native.final_exit = false;
    }
}

/// The app exits: a last tick nothing painted after is still owed its settle.
pub(super) fn exit(app: &mut QuantickApp) {
    app.presentation.native.pump.set_active(false);
    let owed = std::mem::take(&mut app.presentation.native.unpainted);
    if let Some(ctx) = app.presentation.context.clone().filter(|_| owed) {
        app.presentation.native.unpainted = true;
        super::frame::settle(app, &ctx, super::instant_now());
    }
}

pub(super) fn draw(app: &mut QuantickApp, ui: &mut egui::Ui, now: Instant) {
    let ctx = &ui.ctx().clone();
    app.presentation.native.unpainted = false;
    app.presentation.native.released = false;
    app.presentation.native.escape = false;
    if app.runtime.tabs.windows().window(WindowId::ROOT).is_some() {
        paint(app, ui, WindowId::ROOT, now);
        let (widgets, reads) = (&mut app.surfaces.widgets, (&app.config, app.runtime.tz));
        for id in crate::widget_surfaces::draw(ctx, widgets, &mut app.runtime.tabs, reads) {
            quantick_shell_runtime::hand_calls::close_widget(app.as_window(), id);
        }
    }
    let windows: Vec<_> = app
        .runtime
        .tabs
        .windows()
        .windows()
        .iter()
        .map(|window| window.id)
        .filter(|id| *id != WindowId::ROOT)
        .collect();
    for window in windows {
        if app.runtime.tabs.windows().window(window).is_none() {
            continue;
        }
        // eframe reapplies builders after sibling/root output, so a one-shot
        // Visible(true) cannot undo the initial hidden builder permanently.
        let builder = egui::ViewportBuilder::default()
            .with_title(quantick_platform::window_title(window.0))
            .with_decorations(false)
            .with_inner_size([1100.0, 760.0])
            .with_min_inner_size([340.0, 240.0])
            .with_visible(!app.presentation.native.positions.contains_key(&window));
        ctx.show_viewport_immediate(viewport(window), builder, |child, class| {
            if class == egui::ViewportClass::EmbeddedWindow {
                egui::Window::new("Quantick market")
                    .id(egui::Id::unique(("embedded_market", window.0)))
                    .show(&child.ctx().clone(), |_| {
                        paint(app, child, window, now);
                    });
            } else {
                paint(app, child, window, now);
            }
        });
    }
    if app
        .presentation
        .native
        .gesture
        .active()
        .is_some_and(|token| {
            !app.runtime
                .tabs
                .windows()
                .begin_drag(token.tab())
                .is_ok_and(|current| current == token)
        })
    {
        app.presentation.native.gesture.cancel();
    }
    finish_drag(&mut app.presentation.native, &mut app.runtime.tabs, ctx);
    let focused = app.runtime.tabs.windows().focused();
    present(app, focused);
    super::frame::settle(app, ctx, now);
    let (live, native) = (app.runtime.tabs.windows(), &mut app.presentation.native);
    // Final-child close queues a root Close event for the next update.
    // Keep scheduling until eframe consumes it and calls on_exit.
    native
        .pump
        .set_active(live.window(WindowId::ROOT).is_none());
    native.titles.retain(|id, _| live.window(*id).is_some());
    native.strips.retain(|id, _| live.window(*id).is_some());
    native.positions.retain(|id, _| live.window(*id).is_some());
    native.observed.retain(|id, _| live.window(*id).is_some());
    native.placements.retain(|id, _| live.window(*id).is_some());
    let open: Vec<_> = live.windows().iter().map(|w| viewport(w.id)).collect();
    app.surfaces.script_editor.view.keep_windows(&open);
}

/// Whether the app asks something [`crate::widgets::ask`] paints: no key of any
/// window acts then but the kill switch. A question missing here leaves
/// the order keys live under it.
/// The remove dialog counts while its chart's window shows it.
pub(super) fn question_up(app: &mut QuantickApp) -> bool {
    let (native, remove) = (&app.presentation.native, &mut app.surfaces.remove_chart);
    let (current, dialogs) = (&app.chrome.title_bar, &app.surfaces.layout_dialogs);
    let mut windows = app.runtime.tabs.windows().windows().iter();
    app.chrome.window_menu.tab_workspace.asking()
        || dialogs.model_state.pending_delete().is_some()
        || windows.any(|window| {
            let title = native.titles.get(&window.id).unwrap_or(current);
            !title.surface.is_home() && remove.scoped(window.selected().0).0.open().is_some()
        })
}

/// The close or switch prompt in the `focused` window: the answer given.
pub(super) fn prompt_answer(
    focused: WindowId,
    menu: &quantick_session::workspace_menu::WorkspaceMenuState,
    ctx: &egui::Context,
) -> Option<WorkspaceCommand> {
    let ask = |prompt: &_| crate::widgets::ask(ctx, prompt);
    (viewport(focused) == ctx.viewport_id())
        .then(|| quantick_shell_runtime::frame_upkeep::answer_workspace_prompt(menu, ask))
        .flatten()
}

/// Answer a close of `window`, shown in `target`: whether one was asked. An
/// exit that has a question for the trader brings a minimised window back to
/// ask it.
fn answer_close(
    app: &mut QuantickApp,
    ctx: &egui::Context,
    window: WindowId,
    target: egui::ViewportId,
) -> bool {
    let info = ctx.input(|input| input.raw.viewports.get(&target).cloned());
    let info = info.unwrap_or_default();
    let asked = info.close_requested();
    let tell = |command| ctx.send_viewport_cmd_to(target, command);
    if asked && window == WindowId::ROOT && app.runtime.plugin_route.keeps_open() {
        tell(egui::ViewportCommand::CancelClose);
    } else if app.runtime.tabs.windows().window(window).is_none() {
        tell(egui::ViewportCommand::Visible(false));
        if app.presentation.native.final_exit {
            tell(egui::ViewportCommand::Close);
        } else if asked {
            tell(egui::ViewportCommand::CancelClose);
        }
    } else if asked {
        // An exit under way takes every window as it stands.
        if app.presentation.native.final_exit {
            return true;
        }
        // The main window's close quits, as the last window's does.
        if window == WindowId::ROOT || app.runtime.tabs.windows().windows().len() == 1 {
            let tabs = app.runtime.tabs.iter_with_ids().map(|(id, _)| id).collect();
            let exit = WorkspaceCommand::Close(CloseScope::App, tabs);
            apply_menu_command_on(app, ctx, MenuCommand::Workspace(exit));
            let close = &mut app.chrome.window_menu.tab_workspace.close;
            if !app.presentation.native.exit_when_settled(close, ctx) {
                tell(egui::ViewportCommand::CancelClose);
                // The question shows in the window asked to close.
                // It is live, checked above; a refusal leaves focus as it is.
                _ = app.runtime.tabs.focus_window(window);
                tell(egui::ViewportCommand::Focus);
                if info.minimized == Some(true) {
                    tell(egui::ViewportCommand::Minimized(false));
                }
            }
            return true;
        }
        tell(egui::ViewportCommand::CancelClose);
        if let Err(error) = app.runtime.tabs.close_window(window) {
            tracing::error!(target: "quantick::app", schema_version = 1_u8, event_code = "NATIVE_CLOSE_REFUSED", window = window.0, ?error, action = "cancel_close", "a native window could not be closed");
        } else if target != ctx.viewport_id() {
            // A child told from a hidden tick has no paint to drop it.
            tell(egui::ViewportCommand::Visible(false));
        }
    }
    asked
}

pub(super) fn paint(app: &mut QuantickApp, ui: &mut egui::Ui, window: WindowId, now: Instant) {
    let ctx = &ui.ctx().clone();
    if window != WindowId::ROOT {
        quantick_platform::attach_dpi_child(window.0);
        if answer_close(app, ctx, window, ctx.viewport_id()) {
            return;
        }
    }
    present(app, window);
    if !app.presentation.native.observed.contains_key(&window) {
        ctx.send_viewport_cmd(egui::ViewportCommand::Title(
            quantick_platform::window_title(window.0),
        ));
    }
    #[cfg(test)]
    {
        app.presentation.native.exposed_for_test = Some(window);
    }
    control::observe(&mut app.presentation.native, ctx, window);
    if let Some(placement) = app.presentation.native.placements.remove(&window) {
        let scale = ctx.pixels_per_point();
        ctx.send_viewport_cmd(egui::ViewportCommand::OuterPosition(egui::pos2(
            placement.x_px as f32 / scale,
            placement.y_px as f32 / scale,
        )));
        ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(egui::vec2(
            placement.width_px as f32 / scale,
            placement.height_px as f32 / scale,
        )));
    }
    if let Some(position) = app.presentation.native.positions.remove(&window) {
        let scale = ctx.pixels_per_point();
        ctx.send_viewport_cmd(egui::ViewportCommand::OuterPosition(egui::pos2(
            position.x / scale,
            position.y / scale,
        )));
        ctx.send_viewport_cmd(egui::ViewportCommand::Visible(true));
    }
    // Observe Escape before rail/dialog keyboard consumers remove its event.
    app.presentation.native.escape |= ctx.input(|input| input.key_pressed(egui::Key::Escape));
    app.chrome.title_bar.strip.reveal = app.presentation.native.gesture.reveal(window);
    if ctx.input(|input| input.viewport().focused.unwrap_or(false))
        && let Err(error) = app.runtime.tabs.focus_window(window)
    {
        tracing::error!(target: "quantick::app", schema_version = 1_u8, event_code = "NATIVE_FOCUS_REFUSED", window = window.0, ?error, action = "ignore_focus", "a native window could not take focus");
    }
    capture_frame(app, ctx, true);
    super::frame::paint(app, ui, now);
    if app.runtime.tabs.windows().window(window).is_none() {
        if window == WindowId::ROOT {
            ctx.send_viewport_cmd(egui::ViewportCommand::Visible(false));
        }
        return;
    }
    observe_strip(app, ctx, window);
    capture_frame(app, ctx, false);
}

fn capture_frame(app: &mut QuantickApp, ctx: &egui::Context, before: bool) {
    if !app
        .control
        .control_access
        .as_ref()
        .is_some_and(super::control_host::ControlAccess::needs_window_frame)
    {
        return;
    }
    super::control_host::lend_gateway(app, |access, app| {
        if before {
            super::screenshot::harvest_screenshot(access, app, ctx);
        } else {
            let reads = super::window_health::WindowReads { ctx, surface: None };
            access.finish_window_frame(app, &reads);
        }
    });
}

/// egui-winit divides both desktop origin and client coordinates by the
/// viewport's full pixels-per-point. Multiply both before crossing monitors.
fn observe_strip(app: &mut QuantickApp, ctx: &egui::Context, window: WindowId) {
    let palette = crate::theme::get(ctx);
    let scale = ctx.pixels_per_point();
    let origin = ctx
        .input(|input| input.viewport().inner_rect.map(|rect| rect.min))
        .unwrap_or_default();
    let at = |point: egui::Pos2| Point {
        x: point.x,
        y: point.y,
    };
    let physical = |point: egui::Pos2| Point::physical(at(origin), at(point), scale);
    let rect = |rect: egui::Rect| tab_drag::Rect {
        min: physical(rect.min),
        max: physical(rect.max),
    };
    let indices: Vec<_> = app.runtime.tabs.window_indices(window).collect();
    if let Some(bounds) = app.chrome.title_bar.strip.bounds {
        let chips: Vec<_> = app
            .chrome
            .title_bar
            .strip
            .tab_ids
            .iter()
            .filter_map(|(id, bounds, ..)| {
                Some((
                    quantick_workspace::arrangement::TabId(*id),
                    indices
                        .iter()
                        .position(|candidate| app.runtime.tabs.id_at(*candidate) == *id)?,
                    rect(*bounds),
                ))
            })
            .collect();
        let mut exclusions: Vec<_> = app
            .chrome
            .title_bar
            .strip
            .close
            .iter()
            .copied()
            .map(rect)
            .collect();
        exclusions.extend(
            [
                app.chrome.title_bar.strip.home,
                app.chrome.title_bar.strip.add,
                app.chrome.title_bar.strip.overflow,
            ]
            .into_iter()
            .flatten()
            .map(rect),
        );
        app.presentation.native.strips.insert(
            window,
            Strip {
                window,
                bounds: rect(bounds),
                chips,
                exclusions,
                chrome: rect(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(ctx.content_rect().width(), super::title_bar::HEIGHT),
                )),
                order: indices
                    .iter()
                    .map(|index| {
                        quantick_workspace::arrangement::TabId(app.runtime.tabs.id_at(*index))
                    })
                    .collect(),
            },
        );
    }
    let native = &mut app.presentation.native;
    if native
        .gesture
        .active()
        .is_some_and(|drag| drag.source() == window)
    {
        ctx.input(|input| {
            if let Some(point) = input.pointer.latest_pos() {
                native.pointer = Some(physical(point));
            }
            native.released |= input.pointer.any_released();
            native.escape |= input.key_pressed(egui::Key::Escape);
        });
    }
    if let (Some(drag), Some(point)) = (native.gesture.active(), native.pointer) {
        let strips = eligible_strips(native, point).unwrap_or_default();
        let drop = tab_drag::destination(drag, point, &strips);
        if drop.target == TransferTarget::Window(window)
            && let Some(x) = drop.marker_x
        {
            let x = x / scale - origin.x;
            if let Some(bounds) = app.chrome.title_bar.strip.bounds {
                paint_insertion(ctx, bounds, x, palette.amber());
            }
        }
    }
}

fn paint_insertion(ctx: &egui::Context, bounds: egui::Rect, x: f32, ink: egui::Color32) {
    let palette = crate::theme::get(ctx);
    let layer = egui::LayerId::new(egui::Order::Foreground, egui::Id::unique("tab_insertion"));
    let prims = quantick_appearance::chrome_scene::tab_insertion_line(
        crate::scene_painter::boxed(bounds),
        x,
        crate::scene_painter::premultiplied(ink),
    );
    crate::scene_painter::paint(
        &ctx.layer_painter(layer),
        egui::Pos2::ZERO,
        &prims,
        &palette,
    );
}

fn finish_drag(native: &mut NativeWindows, tabs: &mut ArrangementHost, ctx: &egui::Context) {
    if native.gesture.active().is_none() {
        return;
    }
    if native.escape {
        native.gesture.cancel();
        return;
    }
    if !native.released {
        if let Some(point) = native.pointer {
            let strips = eligible_strips(native, point).unwrap_or_default();
            native.gesture.hover(point, &strips);
        }
        return;
    }
    let Some(point) = native.pointer else {
        native.gesture.cancel();
        return;
    };
    let Some(strips) = eligible_strips(native, point) else {
        native.gesture.cancel();
        return;
    };
    let Some((drag, drop)) = native.gesture.release(point, &strips, false) else {
        return;
    };
    if !drop.eligible {
        return;
    }
    if let Ok(result) = tabs.commit_tab_drag(drag, drop.target, drop.position) {
        if drop.target == TransferTarget::NewWindow {
            // Native builder positions are reapplied using the destination
            // monitor's scale. Retain physical pixels until that scale is known.
            native.request_position(
                result.destination,
                Point {
                    x: point.x - 80.0,
                    y: point.y - 20.0,
                },
            );
        }
        ctx.send_viewport_cmd_to(viewport(result.destination), egui::ViewportCommand::Focus);
        ctx.request_repaint();
    }
}

fn eligible_strips(native: &NativeWindows, point: Point) -> Option<Vec<Strip>> {
    #[cfg(all(windows, not(test)))]
    let exposure =
        tab_drag::Exposure::Native(quantick_platform::window_at(point.x, point.y).map(WindowId));
    #[cfg(test)]
    let exposure = tab_drag::Exposure::Native(native.exposed_for_test);
    #[cfg(all(not(windows), not(test)))]
    let exposure = tab_drag::Exposure::Unavailable;
    tab_drag::eligible_strips(
        native.gesture.active(),
        point,
        &native.strips.values().cloned().collect::<Vec<_>>(),
        exposure,
    )
}
