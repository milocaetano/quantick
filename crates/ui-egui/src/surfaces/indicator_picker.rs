//! Centered indicator library and active-slot management.
use super::{SurfaceEnv, SurfaceResponse, ViewContext};
use crate::theme;
use eframe::egui;
use egui_phosphor::regular as icons;
use quantick_stores::indicator_picker::{Category, Choice};
use quantick_ui_model::UpdateSession;
use quantick_ui_model::indicator_picker::{
    ActiveAction, ActiveEntry, Effect, Intent, Model, State, Status,
};

#[cfg(test)]
pub(crate) type IndicatorPickerSurface = super::Adapter<Model, View>;

#[derive(Default)]
pub(crate) struct View {
    keyboard: Option<(Vec<egui::Event>, std::collections::HashSet<egui::Key>)>,
}
fn keyboard_event(event: &egui::Event) -> bool {
    matches!(
        event,
        egui::Event::Key { .. }
            | egui::Event::Text(_)
            | egui::Event::Paste(_)
            | egui::Event::Copy
            | egui::Event::Cut
            | egui::Event::Ime(_)
    )
}

impl super::View<Model> for View {
    /// Hold keyboard input away from the chrome until the modal paints it.
    fn capture_keyboard(&mut self, state: &State, ctx: &egui::Context) {
        if state.picker.target.is_some() {
            self.keyboard = Some(ctx.input_mut(|input| {
                let mut keyboard = Vec::new();
                input.events.retain(|event| {
                    if keyboard_event(event) {
                        keyboard.push(event.clone());
                        false
                    } else {
                        true
                    }
                });
                (keyboard, std::mem::take(&mut input.keys_down))
            }));
        }
    }

    fn id(&self) -> &'static str {
        "indicator-picker"
    }
    #[cfg(any(feature = "scenario-harness", test))]
    fn apply_env_hook(&mut self, env: &SurfaceEnv<'_>) -> Option<Intent> {
        if crate::hooks::captured::var("QUANTICK_INDICATOR_PICKER").is_some_and(|v| v == "1") {
            Some(Intent::Open((env.active_tab, env.picker_pane_id)))
        } else {
            None
        }
    }
    fn paint_updated(
        &mut self,
        session: &mut UpdateSession<'_, Model>,
        target: &mut ViewContext<'_>,
        _env: Option<&SurfaceEnv<'_>>,
    ) {
        let ctx = target.context();
        let palette = theme::get(ctx);
        if session.state().picker.target.is_none() {
            return;
        }
        if let Some((events, keys)) = self.keyboard.take() {
            ctx.input_mut(|input| {
                input.events.extend(events);
                input.keys_down = keys;
            });
        }
        let escape =
            ctx.input_mut(|input| input.consume_key(egui::Modifiers::NONE, egui::Key::Escape));
        let mut intents = Vec::new();
        let mut open = true;
        let available = ctx.content_rect().size();
        let width = (available.x - 32.0).clamp(240.0, 760.0);
        let height = (available.y - 120.0).clamp(100.0, 440.0);
        // The foreground scrim consumes pointer input before it reaches the chart.
        let scrim = egui::Area::new(egui::Id::unique("indicator-picker-scrim"))
            .order(egui::Order::Foreground)
            .fixed_pos(ctx.content_rect().min)
            .show(ctx, |ui| {
                let (rect, response) =
                    ui.allocate_exact_size(available, egui::Sense::click_and_drag());
                let prims = quantick_appearance::chrome_scene::modal_scrim(
                    crate::scene_painter::boxed(rect),
                );
                crate::scene_painter::paint(ui.painter(), egui::Pos2::ZERO, &prims, &palette);
                response
            })
            .inner;
        egui::Window::new("Indicators")
            .id(egui::Id::unique(self.id()))
            .order(egui::Order::Foreground)
            .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
            .resizable(false)
            .collapsible(false)
            .title_bar(false)
            .fixed_size(egui::vec2(width, height + 60.0))
            .frame(egui::Frame::window(&ctx.global_style()).inner_margin(egui::Margin::same(16)))
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    ui.label(
                        egui::RichText::new("Indicators")
                            .font(palette.font_at(quantick_appearance::FontRole::Heading, 20.0))
                            .strong(),
                    );
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        open &= !ui
                            .button(icons::X)
                            .on_hover_text("Close indicators")
                            .clicked();
                    });
                });
                ui.separator();
                let mut query = session.state().picker.query.clone();
                let search = ui.add_sized(
                    [ui.available_width(), 30.0],
                    egui::TextEdit::singleline(&mut query)
                        .hint_text("Search indicators")
                        .char_limit(256),
                );
                if search.changed() {
                    session.update(Intent::Query(query));
                }
                if session.state().focus_requested {
                    search.request_focus();
                    session.update(Intent::FocusHandled);
                }
                ui.add_space(8.0);
                ui.separator();
                ui.horizontal_top(|ui| {
                    ui.vertical(|ui| {
                        ui.set_width(if width < 460.0 { 110.0 } else { 160.0 });
                        let mut category = session.state().picker.category;
                        for value in Category::ALL {
                            ui.selectable_value(&mut category, value, value.label());
                        }
                        if category != session.state().picker.category {
                            session.update(Intent::Category(category));
                        }
                    });
                    ui.separator();
                    ui.vertical(|ui| {
                        ui.set_width(ui.available_width());
                        egui::ScrollArea::vertical()
                            .id_salt("indicator-results")
                            .max_height(height)
                            .auto_shrink([false, false])
                            .show(ui, |ui| {
                                if let Some(message) = session.state().empty_message() {
                                    ui.label(message);
                                }
                                if session.state().picker.category == Category::Active {
                                    draw_active(ui, &session.state().active, &mut intents);
                                } else {
                                    for entry in &session.state().entries {
                                        if let Choice::Script(index) = &entry.choice {
                                            ui.horizontal(|ui| {
                                                ui.label(&entry.name);
                                                if ui.small_button("View source").clicked() {
                                                    intents.push(Intent::ViewSource(*index));
                                                }
                                                if ui.small_button("Add to chart").clicked() {
                                                    intents.push(Intent::SelectEntry(
                                                        entry.choice.clone(),
                                                    ));
                                                }
                                            });
                                            continue;
                                        }
                                        if ui
                                            .allocate_ui_with_layout(
                                                egui::vec2(ui.available_width(), 32.0),
                                                egui::Layout::left_to_right(egui::Align::Center)
                                                    .with_main_align(egui::Align::Min)
                                                    .with_main_justify(true),
                                                |ui| ui.selectable_label(false, &entry.name),
                                            )
                                            .inner
                                            .clicked()
                                        {
                                            intents.push(Intent::SelectEntry(entry.choice.clone()));
                                        }
                                    }
                                }
                            });
                    });
                });
            });
        // A press raises the layer under it, and the scrim shares this layer
        // order: left alone, it would cover the window and take every click.
        ctx.move_to_top(egui::LayerId::new(
            egui::Order::Foreground,
            egui::Id::unique(self.id()),
        ));
        if !open || escape || scrim.clicked() {
            intents.push(Intent::Close);
        }
        // The chart paints after surfaces; it must never see this modal's keys.
        ctx.input_mut(|input| {
            input.events.retain(|event| !keyboard_event(event));
            input.keys_down.clear();
        });
        for intent in intents {
            session.update(intent);
        }
    }
}

fn draw_active(ui: &mut egui::Ui, entries: &[ActiveEntry], intents: &mut Vec<Intent>) {
    let palette = theme::get(ui.ctx());
    for entry in entries {
        ui.horizontal(|ui| {
            // Status dot: honest state at a glance — errored beats hidden.
            let (dot, color) = match entry.status() {
                Status::Errored => (icons::WARNING_CIRCLE, palette.sell()),
                Status::Stale => (icons::WARNING, palette.accent()),
                Status::Hidden => (icons::EYE_SLASH, palette.text_muted()),
                Status::Running => (icons::CIRCLE, palette.buy()),
            };
            ui.label(egui::RichText::new(dot).color(color));
            ui.label(&entry.label);
            for (action, icon) in [
                (
                    ActiveAction::ToggleHidden,
                    if entry.hidden {
                        icons::EYE
                    } else {
                        icons::EYE_SLASH
                    },
                ),
                (ActiveAction::Settings, icons::GEAR),
                (ActiveAction::Remove, icons::TRASH),
            ] {
                if ui.small_button(icon).on_hover_text(action.hint()).clicked() {
                    intents.push(Intent::ActiveAction(entry.slot, action));
                }
            }
        });
    }
}

#[cfg(any(feature = "scenario-harness", test))]
crate::hooks::declare_hooks!["QUANTICK_INDICATOR_PICKER"];

pub(crate) fn effects(effects: Vec<Effect>) -> SurfaceResponse {
    SurfaceResponse::effect_if(
        !effects.is_empty(),
        super::HostEffect::IndicatorPicker(effects),
    )
}

/// The pre-draw refresh; rows only while open or a launch hook may open it in this draw.
pub(crate) fn refresh(
    registry: &mut super::Surfaces,
    target: (u64, u64),
    views: &[quantick_chart::indicator_views::IndicatorView],
    scripts: &[quantick_stores::script_library::ScriptEntry],
) {
    let picker = &registry.indicator_picker.model_state.picker;
    let open = registry.hooks_pending() || picker.target.is_some();
    let views = if open { views } else { &[] };
    let refresh = Intent::Refresh {
        target,
        scripts: scripts.to_vec(),
        active: views
            .iter()
            .map(|view| ActiveEntry {
                slot: view.slot.0,
                label: view.label().to_owned(),
                hidden: view.hidden,
                errored: view.error.is_some(),
                stale: view.stale.is_some(),
            })
            .collect(),
    };
    registry.update(super::HostIntent::IndicatorPicker(Box::new(refresh)));
}

#[cfg(test)]
#[path = "indicator_picker_tests.rs"]
mod indicator_picker_tests;
