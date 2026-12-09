//! Title-control painting over cached state; viewport commands are host effects.
use crate::scene_painter;
use crate::surfaces::{HostEffect, SurfaceEnv, SurfaceResponse, ViewContext};
use crate::theme;
use eframe::egui;
use quantick_appearance::chrome_scene::{self, WindowButton};
use quantick_control_handlers::wire::window_menu::{
    AGENT_PILL_CONTROL, AGENT_PILL_LABEL, KEBAB_CONTROL,
};
use quantick_ui_model::chrome_title_bar::{Action, Effects, Intent, Model, State};
pub(crate) const HEIGHT: f32 = 36.0;
pub(crate) const WINDOW_BUTTON_WIDTH: f32 = 46.0;
const DRAG_WIDTH: f32 = 32.0;
/// Keeps the drag region's edge off the `+`, so a press on one never reads as
/// the other.
const DRAG_GAP: f32 = 1.0;
/// The `⋮` button: wide enough to find, as tall as a tab.
pub(crate) const KEBAB_WIDTH: f32 = 36.0;
const KEBAB_GLYPH_PX: f32 = 18.0;
const AGENT_PILL_WIDTH: f32 = 72.0;
const AGENT_TEXT_PX: f32 = 11.0;

#[derive(Default)]
pub(crate) struct View {
    pub controls: Vec<(&'static str, egui::Rect)>,
    pub kebab_pressed: bool,
}
impl crate::surfaces::View<Model> for View {
    fn id(&self) -> &'static str {
        "title_bar"
    }
    fn paint(
        &mut self,
        state: &State,
        target: &mut ViewContext<'_>,
        _: Option<&SurfaceEnv<'_>>,
    ) -> Option<Intent> {
        let state = state.snapshot.as_ref()?;
        let ui = target.ui.as_deref_mut()?;
        self.controls.clear();
        let mut actions = Vec::new();
        let pill_width = if state.agent_on {
            AGENT_PILL_WIDTH
        } else {
            0.0
        };
        ui.add_space(DRAG_GAP);
        let drag_width =
            (ui.available_width() - 3.0 * WINDOW_BUTTON_WIDTH - KEBAB_WIDTH - pill_width).max(0.0);
        let (_, drag) = ui.allocate_exact_size(
            egui::vec2(drag_width, HEIGHT),
            egui::Sense::click_and_drag(),
        );
        let bounds = drag.rect.intersect(ui.clip_rect());
        if bounds.is_positive() {
            self.controls.push(("drag", bounds));
        }
        if drag.double_clicked() {
            actions.push(Action::ToggleMaximize);
        } else if drag.drag_started() {
            actions.push(Action::StartDrag);
        }
        if state.agent_on && agent_pill(ui, self) {
            actions.push(Action::Agent);
        }
        if kebab(ui, self, state) {
            actions.push(Action::Menu);
        }
        let (maximize, maximize_hint) = if state.maximized {
            (WindowButton::Restore, "Restore window")
        } else {
            (WindowButton::Maximize, "Maximize window")
        };
        for (id, hint, action, glyph) in [
            (
                "minimize",
                "Minimize window",
                Action::Minimize,
                WindowButton::Minimize,
            ),
            ("maximize", maximize_hint, Action::ToggleMaximize, maximize),
            ("close", "Close window", Action::Close, WindowButton::Close),
        ] {
            let button = window_button(ui, glyph, hint).on_hover_text(hint);
            let bounds = button.rect.intersect(ui.clip_rect());
            if bounds.is_positive() {
                self.controls.push((id, bounds));
            }
            if button.clicked() {
                actions.push(action);
            }
        }
        (!actions.is_empty()).then_some(Intent::Actions(actions))
    }
}
pub(crate) fn effects(effects: Effects) -> SurfaceResponse {
    if effects.0.is_empty() {
        return SurfaceResponse::default();
    }
    SurfaceResponse {
        model_effects: vec![HostEffect::ChromeTitleBar(effects)],
    }
}
pub(crate) fn tab_width(width: f32, agent: bool) -> f32 {
    (width
        - 3.0 * WINDOW_BUTTON_WIDTH
        - KEBAB_WIDTH
        - if agent { AGENT_PILL_WIDTH } else { 0.0 }
        - DRAG_GAP
        - if width >= 600.0 { DRAG_WIDTH } else { 0.0 })
    .max(0.0)
}
fn kebab(
    ui: &mut egui::Ui,
    title: &mut View,
    state: &quantick_ui_model::chrome_title_bar::Snapshot,
) -> bool {
    let palette = theme::get(ui.ctx());
    let glyph =
        egui::RichText::new(egui_phosphor::regular::DOTS_THREE_VERTICAL).size(KEBAB_GLYPH_PX);
    let surface = scene_painter::reserve(ui.painter());
    let button = ui
        .add_sized(
            [KEBAB_WIDTH, crate::tabstrip::CHIP_HEIGHT],
            egui::Button::new(glyph).frame(false),
        )
        .on_hover_text(&state.menu_hover);
    title.kebab_pressed = state.menu_open || button.is_pointer_button_down_on();
    if title.kebab_pressed {
        let fill = [chrome_scene::menu_press(scene_painter::bounds(button.rect))];
        scene_painter::paint_under(ui.painter(), surface, egui::Pos2::ZERO, &fill, &palette);
    }
    let bounds = button.rect.intersect(ui.clip_rect());
    if bounds.is_positive() {
        title.controls.push((KEBAB_CONTROL, bounds));
    }
    button.clicked()
}

/// The pill naming local agent access, shown only while it is on.
fn agent_pill(ui: &mut egui::Ui, title: &mut View) -> bool {
    let palette = theme::get(ui.ctx());
    let face = egui::RichText::new(AGENT_PILL_LABEL)
        .size(AGENT_TEXT_PX)
        .color(palette.amber());
    let pill = ui
        .add_sized(
            [AGENT_PILL_WIDTH, crate::tabstrip::CHIP_HEIGHT],
            egui::Button::new(face).frame(false),
        )
        .on_hover_text("Local agent access is on. Click to manage it.");
    let outline = [chrome_scene::agent_pill(scene_painter::bounds(pill.rect))];
    scene_painter::paint(ui.painter(), egui::Pos2::ZERO, &outline, &palette);
    let bounds = pill.rect.intersect(ui.clip_rect());
    if bounds.is_positive() {
        title.controls.push((AGENT_PILL_CONTROL, bounds));
    }
    pill.clicked()
}

/// A frameless button the size of a native one, its glyph and hover fill
/// laid out by `chrome_scene::window_button`.
fn window_button(ui: &mut egui::Ui, glyph: WindowButton, hint: &str) -> egui::Response {
    let palette = theme::get(ui.ctx());
    let response = ui.add_sized(
        [WINDOW_BUTTON_WIDTH, HEIGHT],
        egui::Button::new("").frame(false),
    );
    response
        .widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, ui.is_enabled(), hint));
    let hot = response.hovered() || response.has_focus();
    let rect = scene_painter::bounds(response.rect);
    let prims = chrome_scene::window_button(glyph, rect, hot, &palette.resolved);
    scene_painter::paint(ui.painter(), egui::Pos2::ZERO, &prims, &palette);
    response
}
