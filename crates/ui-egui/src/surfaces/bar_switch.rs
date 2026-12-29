//! Paint the quick bar switch; engine-backed decisions live in ui-model.
use super::{SurfaceEnv, SurfaceResponse, ViewContext};
use crate::theme;
use eframe::egui;
pub(crate) use quantick_ui_model::bar_switch::BarSwitchRequest;
use quantick_ui_model::bar_switch::{Intent, Model};

const ID: &str = "bar_switch";
const TOP_MARGIN_PX: f32 = 24.0;
const WIDTH_PX: f32 = 260.0;

#[derive(Default)]
pub(crate) struct View;
impl super::View<Model> for View {
    fn paint_updated(
        &mut self,
        session: &mut quantick_ui_model::UpdateSession<'_, Model>,
        target: &mut ViewContext<'_>,
        env: Option<&SurfaceEnv<'_>>,
    ) {
        let Some(env) = env else {
            return;
        };
        let ctx = target.context();
        let query_id = egui::Id::unique(ID).with("query");
        let text_focused = text_field_focused(ctx);
        let idle = session.state().open().is_none() && !text_focused;
        let text = if idle { typed_text(ctx) } else { String::new() };
        let address_changed = session
            .state()
            .open()
            .is_some_and(|open| open.tab != env.active_tab || open.side != env.focused_side);
        if address_changed || (session.state().open().is_none() && !text.is_empty()) {
            session.update(Intent::Observe {
                tab: env.active_tab,
                side: env.focused_side,
                text,
                widget_focused: text_focused,
                modified: ctx.input(|i| i.modifiers.ctrl || i.modifiers.command || i.modifiers.alt),
            });
        }
        if session.state().open().is_none() {
            if address_changed {
                ctx.memory_mut(|memory| memory.surrender_focus(query_id));
            }
            return;
        }
        let typing = ctx.memory(|memory| memory.has_focus(query_id));
        let escape = crate::popup::take_escape(ctx, egui::Id::unique(ID));
        let (enter, down, up) = ctx.input(|input| {
            (
                typing && input.key_pressed(egui::Key::Enter),
                typing && input.key_pressed(egui::Key::ArrowDown),
                typing && input.key_pressed(egui::Key::ArrowUp),
            )
        });
        let was_focus_pending = session
            .state()
            .open()
            .is_some_and(|open| open.focus_pending);
        let mut window = egui::Window::new("Bars")
            .id(egui::Id::unique(ID))
            .title_bar(false)
            .collapsible(false)
            .auto_sized()
            .order(egui::Order::Foreground);
        window = match env.focused_chart_area {
            Some(area) => {
                window.fixed_pos(area.center_top() + egui::vec2(-WIDTH_PX / 2.0, TOP_MARGIN_PX))
            }
            None => window.anchor(egui::Align2::CENTER_TOP, egui::vec2(0.0, 96.0)),
        };

        let shown = window.show(ctx, |ui| switch_body(ui, session, query_id, (down, up)));
        let clicked = shown.as_ref().and_then(|shown| shown.inner).flatten();
        let over_list = shown.is_some_and(|shown| shown.response.contains_pointer());
        // Painting keeps the switch open; if it closed, there is nothing to settle.
        let Some(open) = session.state().open() else {
            return;
        };
        let abandoned =
            !was_focus_pending && !ctx.memory(|memory| memory.has_focus(query_id)) && !over_list;
        if clicked.is_some() || enter || escape || abandoned || open.query.is_empty() {
            session.update(Intent::Finish {
                clicked,
                enter,
                escape,
                abandoned,
            });
        }
        if session.state().open().is_none() {
            ctx.memory_mut(|memory| memory.surrender_focus(query_id));
        }
    }
    #[cfg(any(feature = "harness", test))]
    fn apply_env_hook(&mut self, env: &SurfaceEnv<'_>) -> Option<Intent> {
        quantick_feed::hooks::captured::var("QUANTICK_BAR_SWITCH")
            .filter(|query| !query.is_empty())
            .map(|query| Intent::Open {
                tab: env.active_tab,
                side: env.focused_side,
                query,
                follows_focus: true,
            })
    }
}

/// Whether a text field currently holds keyboard focus; non-text widgets
/// (such as a focused button) still let typed digits open the switch.
fn text_field_focused(ctx: &egui::Context) -> bool {
    ctx.memory(|memory| memory.focused())
        .is_some_and(|id| egui::TextEdit::load_state(ctx, id).is_some())
}

/// The text typed this frame, which opens the switch when nothing else is listening.
fn typed_text(ctx: &egui::Context) -> String {
    ctx.input(|input| {
        let typed = input.events.iter().filter_map(|event| match event {
            egui::Event::Text(text) => Some(text.as_str()),
            _ => None,
        });
        typed.collect()
    })
}

/// The query box and the candidate rows under it; the row picked, if any.
fn switch_body(
    ui: &mut egui::Ui,
    session: &mut quantick_ui_model::UpdateSession<'_, Model>,
    query_id: egui::Id,
    (down, up): (bool, bool),
) -> Option<usize> {
    ui.set_width(WIDTH_PX);
    let (ctx, palette) = (ui.ctx().clone(), theme::get(ui.ctx()));
    let open = session.state().open()?;
    let mut query = open.query.clone();
    let focus_pending = open.focus_pending;
    let edit = ui.add(
        egui::TextEdit::singleline(&mut query)
            .id(query_id)
            .hint_text("bar size")
            .desired_width(f32::INFINITY),
    );
    if focus_pending {
        edit.request_focus();
        if let Some(mut state) = egui::TextEdit::load_state(&ctx, edit.id) {
            let end = egui::text::CCursor::new(query.chars().count());
            state
                .cursor
                .set_char_range(Some(egui::text::CCursorRange::one(end)));
            state.store(&ctx, edit.id);
        }
    }
    // Up and Down walk the list; left to egui they would move focus
    // onto a row, and Enter would then press that row instead. egui
    // honours the filter from the frame after focus arrives.
    ui.memory_mut(|memory| {
        memory.set_focus_lock_filter(
            edit.id,
            egui::EventFilter {
                vertical_arrows: true,
                ..Default::default()
            },
        );
    });
    if query != open.query || down || up {
        session.update(Intent::Edit { query, down, up });
    }
    if focus_pending {
        session.update(Intent::FocusRequested);
    }
    let open = session.state().open()?;
    let candidates = &open.candidates;
    if candidates.is_empty() {
        ui.label(egui::RichText::new("no bar at this size").color(palette.text_support()));
    }
    let mut clicked = None;
    for (index, config) in candidates.iter().enumerate() {
        let row = ui.selectable_label(index == open.selected, config.quick_label());
        if row.clicked() {
            clicked = Some(index);
        }
    }
    clicked
}

/// The chosen rule, sent as the trader's `layout.pane.set_bar_spec` call.
pub(crate) fn effects(request: Option<BarSwitchRequest>) -> SurfaceResponse {
    let model_effects = request.map(|request| super::HostEffect::Hand(request.call()));
    SurfaceResponse {
        model_effects: model_effects.into_iter().collect(),
    }
}

#[cfg(any(feature = "harness", test))]
quantick_feed::hooks::declare_hooks![
    /// `=<digits>[letter]`: the **quick bar switch** over the focused chart, `<digits>` typed.
    /// Sends `Intent::Open`, as the keystroke does
    "QUANTICK_BAR_SWITCH"
];

#[cfg(test)]
#[path = "tests/bar_switch.rs"]
mod bar_switch_tests;
