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

impl super::View<Model> for View {
    /// Hold keyboard input away from the chrome until the modal paints it.
    fn capture_keyboard(&mut self, state: &State, ctx: &egui::Context) {
        if state.picker.target.is_some() {
            self.keyboard = Some(ctx.input_mut(|input| {
                let mut keyboard = Vec::new();
                input.events.retain(|event| {
                    if crate::widgets::keyboard_event(event) {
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
        if quantick_feed::hooks::captured::var("QUANTICK_INDICATOR_PICKER")
            .is_some_and(|v| v == "1")
        {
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
        let mut intents = keyboard_intents(ctx);
        let moved = intents
            .iter()
            .any(|intent| matches!(intent, Intent::MoveSelection(_)));
        for intent in intents.drain(..) {
            session.update(intent);
        }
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
                                    let state = session.state();
                                    for (row, entry) in state.entries.iter().enumerate() {
                                        let selected = row == state.selected;
                                        draw_entry(ui, entry, selected, moved, &mut intents);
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
            input
                .events
                .retain(|event| !crate::widgets::keyboard_event(event));
            input.keys_down.clear();
        });
        for intent in intents {
            session.update(intent);
        }
    }
}

/// Enter adds the selected row, Ctrl+Enter opens its source, the arrows move
/// the selection; the search field keeps every other key.
fn keyboard_intents(ctx: &egui::Context) -> Vec<Intent> {
    ctx.input_mut(|input| {
        let mut intents = Vec::new();
        for (key, step) in [(egui::Key::ArrowUp, -1), (egui::Key::ArrowDown, 1)] {
            while input.consume_key(egui::Modifiers::NONE, key) {
                intents.push(Intent::MoveSelection(step));
            }
        }
        if input.consume_key(egui::Modifiers::COMMAND, egui::Key::Enter) {
            intents.push(Intent::EditSelected);
        } else if input.consume_key(egui::Modifiers::NONE, egui::Key::Enter) {
            intents.push(Intent::AddSelected);
        }
        intents
    })
}

/// One library row: a click adds it; a script row also shows a code icon,
/// on hover or selection, that only opens its source.
fn draw_entry(
    ui: &mut egui::Ui,
    entry: &quantick_stores::indicator_picker::Entry,
    selected: bool,
    scroll: bool,
    intents: &mut Vec<Intent>,
) {
    let (rect, row) =
        ui.allocate_exact_size(egui::vec2(ui.available_width(), 32.0), egui::Sense::click());
    let hovered = ui.rect_contains_pointer(rect);
    let visuals = ui.style().interact_selectable(&row, selected);
    if selected || hovered {
        let fill = if selected {
            ui.visuals().selection.bg_fill
        } else {
            visuals.weak_bg_fill
        };
        ui.painter().rect_filled(rect, visuals.corner_radius, fill);
    }
    ui.painter().text(
        rect.left_center() + egui::vec2(8.0, 0.0),
        egui::Align2::LEFT_CENTER,
        &entry.name,
        egui::TextStyle::Button.resolve(ui.style()),
        visuals.text_color(),
    );
    if selected && scroll {
        row.scroll_to_me(None);
    }
    if let Choice::Script(index) = entry.choice
        && (selected || hovered)
    {
        let icon = egui::Rect::from_center_size(
            rect.right_center() - egui::vec2(20.0, 0.0),
            egui::vec2(28.0, 28.0),
        );
        let code = egui::Button::new(icons::BRACKETS_CURLY).frame_when_inactive(false);
        if ui.put(icon, code).on_hover_text("Source code").clicked() {
            intents.push(Intent::ViewSource(index));
            return;
        }
    }
    if row.clicked() {
        intents.push(Intent::SelectEntry(entry.choice.clone()));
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
quantick_feed::hooks::declare_hooks!["QUANTICK_INDICATOR_PICKER"];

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
