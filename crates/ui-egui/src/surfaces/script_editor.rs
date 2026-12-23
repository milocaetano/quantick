//! The script panel right of the chart, and its app-owned background compiler
//! handle. It paints after the dock, so the chart keeps what is left.
use super::SurfaceResponse;
use eframe::egui;
use egui_phosphor::regular as icons;
use quantick_stores::script_editor::copy_id;
use quantick_stores::script_library::{ScriptEditorAction, ScriptEntry};
use quantick_ui_model::UpdateSession;
use quantick_ui_model::script_editor::{Effect, Intent, Model, State, owns_keys};
use quantick_ui_model::script_editor_host::CompileResult;
use std::{sync::mpsc::Receiver, time::Instant};

/// The panel's width when first opened, in points.
const PANEL_WIDTH: f32 = 520.0;
/// The narrowest the panel resizes to, in points.
const PANEL_MIN_WIDTH: f32 = 320.0;

pub(crate) struct View {
    pub compilation: Option<(u64, Receiver<CompileResult>)>,
    pub epoch: Instant,
    source: String,
    source_revision: Option<u64>,
    /// The keys taken this frame, for the panel to read.
    captured: Option<(Vec<egui::Event>, std::collections::HashSet<egui::Key>)>,
    /// The panel as last painted: viewport, pass, response and source editor.
    painted: Option<(egui::ViewportId, u64, egui::Response, egui::Id)>,
}
impl Default for View {
    fn default() -> Self {
        Self {
            compilation: None,
            epoch: quantick_shell_runtime::metrics::instant_now(),
            source: String::new(),
            source_revision: None,
            captured: None,
            painted: None,
        }
    }
}
impl super::View<Model> for View {
    fn capture_keyboard(&mut self, state: &State, ctx: &egui::Context) {
        // Keys no panel read last frame are stale, never replayed.
        self.captured = None;
        let Some((viewport, pass, ref panel, editor)) = self.painted else {
            return;
        };
        let on_screen = state.editor().document.is_some()
            && viewport == ctx.viewport_id()
            && pass + 1 >= ctx.cumulative_pass_nr();
        let focused = ctx.memory(|memory| memory.focused()).map(|id| id == editor);
        let at = ctx.input(|input| input.pointer.latest_pos());
        let over = at.is_some_and(|at| panel.rect.contains(at));
        let top = at.and_then(|at| ctx.layer_id_at(at));
        let covered = top.is_some_and(|top| top != panel.layer_id);
        if owns_keys(on_screen, focused, over, covered) {
            self.captured = Some(ctx.input_mut(|input| {
                let events = std::mem::take(&mut input.events).into_iter();
                let (taken, left) = events.partition(crate::widgets::keyboard_event);
                input.events = left;
                (taken, std::mem::take(&mut input.keys_down))
            }));
        }
    }
    fn id(&self) -> &'static str {
        "script-editor"
    }
}

impl View {
    fn panel(
        &mut self,
        session: &mut UpdateSession<'_, Model>,
        ui: &mut egui::Ui,
        entries: &[ScriptEntry],
    ) {
        let ctx = &ui.ctx().clone();
        let state = session.state();
        let editor = state.editor();
        let Some(document) = editor.document.as_ref() else {
            self.source.clear();
            self.source_revision = None;
            return;
        };
        if self.source_revision != Some(editor.revision) {
            self.source.clone_from(&document.source);
            self.source_revision = Some(editor.revision);
        }
        let owns = self.captured.is_some();
        if let Some((mut events, keys)) = self.captured.take() {
            ctx.input_mut(|input| {
                input.events.append(&mut events);
                input.keys_down = keys;
            });
        }
        let palette = crate::theme::get(ctx);
        let mut intents = Vec::new();
        let run_key = owns
            && ctx.input_mut(|input| input.consume_key(egui::Modifiers::COMMAND, egui::Key::Enter));
        let mut source_id = egui::Id::NULL;
        let id = egui::Id::unique((ctx.viewport_id(), "script_panel"));
        // Each width mode keeps its own stored width.
        let panel = egui::Panel::right(id.with(state.maximized)).frame(crate::panel_chrome::line_inside(
            egui::Frame::NONE
                .fill(palette.chrome())
                .inner_margin(egui::Margin::symmetric(10, 8)),
            |m| m.left = -1,
        ));
        let panel = if state.maximized {
            panel.exact_size(ui.available_width()).resizable(false)
        } else {
            let widest = (ui.available_width() - PANEL_MIN_WIDTH).max(PANEL_MIN_WIDTH);
            (panel.resizable(true))
                .default_size(PANEL_WIDTH.min(widest))
                .size_range(PANEL_MIN_WIDTH..=widest)
        };
        let shown = panel.show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label(egui::RichText::new(&document.title).strong());
                ui.label(egui::RichText::new(&document.id).color(palette.text_muted()));
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let close = ui.small_button("×").on_hover_text("close the script panel");
                    if close.clicked() {
                        intents.push(Intent::Close);
                    }
                    let (glyph, hover) = if state.maximized {
                        (icons::CORNERS_IN, "give the chart its width back")
                    } else {
                        (icons::CORNERS_OUT, "widen the panel over the chart")
                    };
                    if ui.small_button(glyph).on_hover_text(hover).clicked() {
                        intents.push(Intent::ToggleMaximized);
                    }
                    let run = (ui.button(format!("{} Run", icons::PLAY)))
                        .on_hover_text("save and apply to the chart (Ctrl+Enter)");
                    if run.clicked() || run_key {
                        let source = self.source.clone();
                        intents.push(Intent::Run { source });
                    }
                });
            });
            ui.separator();
            ui.horizontal_wrapped(|ui| {
                if document.read_only {
                    let note = "Built-in script: read only.";
                    ui.label(egui::RichText::new(note).color(palette.amber()));
                }
                let copy =
                    (ui.button("Make a copy")).on_hover_text("an editable copy in your library");
                if copy.clicked() {
                    let new_id = copy_id(&document.id, entries);
                    intents.push(Intent::MakeCopy { new_id });
                }
            });
            ui.separator();
            let footer = if editor.diagnostics.is_some() {
                110.0
            } else {
                28.0
            };
            egui::ScrollArea::both()
                .id_salt("script-editor-source")
                .max_height((ui.available_height() - footer).max(40.0))
                .show(ui, |ui| {
                    let mut readonly = document.source.as_str();
                    let buffer: &mut dyn egui::TextBuffer = if document.read_only {
                        &mut readonly
                    } else {
                        &mut self.source
                    };
                    let response = ui.add(
                        egui::TextEdit::multiline(buffer)
                            .code_editor()
                            .desired_rows(24)
                            .desired_width(f32::INFINITY),
                    );
                    source_id = response.id;
                    if response.changed() {
                        // A refused edit restores the document's text.
                        self.source_revision = None;
                        let source = self.source.clone();
                        let actions = vec![ScriptEditorAction::ReplaceSource { source }];
                        intents.push(Intent::Requests { actions });
                    }
                });
            ui.separator();
            if let Some(error) = &editor.diagnostics {
                egui::ScrollArea::vertical()
                    .id_salt("script-editor-diagnostics")
                    .max_height(80.0)
                    .show(ui, |ui| ui.colored_label(palette.sell(), error));
                ui.label("The chart keeps the last valid version.");
            } else {
                ui.label(state.status());
            }
        });
        crate::dock::note_panel(ctx, id, shown.response.rect);
        let pass = ctx.cumulative_pass_nr();
        self.painted = Some((ctx.viewport_id(), pass, shown.response, source_id));
        if owns {
            ctx.input_mut(|input| {
                input
                    .events
                    .retain(|event| !crate::widgets::keyboard_event(event));
                input.keys_down.clear();
            });
        }
        if editor.dirty || editor.validation_pending() {
            ctx.request_repaint_after(std::time::Duration::from_millis(50));
        }
        for intent in intents {
            session.update(intent);
        }
    }
}

/// Paint the open script's panel after the dock, before the chart takes the
/// rest, and answer what it asked for.
pub(crate) fn draw_panel(
    surface: &mut ScriptEditorSurface,
    ui: &mut egui::Ui,
    entries: &[ScriptEntry],
) -> SurfaceResponse {
    let mut response = SurfaceResponse::default();
    surface.with_updates(
        |effect| response.merge(effect),
        |view, session| view.panel(session, ui, entries),
    );
    response
}

pub(crate) fn effects(effects: Vec<Effect>) -> SurfaceResponse {
    SurfaceResponse::effect_if(
        !effects.is_empty(),
        quantick_ui_model::HostEffect::ScriptEditor(effects),
    )
}

pub(crate) type ScriptEditorSurface = super::Adapter<Model, View>;
