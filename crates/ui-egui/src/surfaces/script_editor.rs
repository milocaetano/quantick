//! The script panel right of the chart, and its app-owned background compiler
//! handle. It paints after the dock, so the chart keeps what is left.
use super::SurfaceResponse;
use crate::widgets::{HeldKeys, hold_keys, release_keys};
use eframe::egui;
use egui::text::{CCursor, CCursorRange, LayoutJob, TextFormat};
use egui_phosphor::regular as icons;
use quantick_stores::script_editor::copy_id;
use quantick_stores::script_library::{ScriptDocument, ScriptEditorAction, ScriptEntry};
use quantick_ui_model::UpdateSession;
use quantick_ui_model::code_edit::{EditKey, Selection, press_all, take_keys};
use quantick_ui_model::script_editor::{Effect, Intent, Model, State, owns_keys};
use quantick_ui_model::script_editor_host::CompileResult;
use quantick_ui_model::source_colours::SourceColours;
use std::sync::mpsc::Receiver;
use std::time::Instant;

#[derive(Default)]
pub(crate) struct View {
    pub compilation: Option<(u64, Receiver<CompileResult>)>,
    /// When the editor's clock started: its first frame.
    pub epoch: Option<Instant>,
    source: String,
    source_revision: Option<u64>,
    colours: SourceColours,
    /// The source's layout, in its colours.
    coloured: LayoutJob,
    /// The keys taken this frame, for the panel to read.
    captured: Option<HeldKeys>,
    /// Keys left for the next frame, so that they act in the order typed.
    later: Vec<egui::Event>,
    /// The panel as last painted: viewport, pass, response and source editor.
    painted: Option<(egui::ViewportId, u64, egui::Response, egui::Id)>,
}
impl super::View<Model> for View {
    fn capture_keyboard(&mut self, state: &State, ctx: &egui::Context) {
        // Keys no panel read last frame are stale, never replayed.
        self.captured = None;
        let mut events = std::mem::take(&mut self.later);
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
            let (typed, keys) = hold_keys(ctx);
            events.extend(typed);
            self.captured = Some((events, keys));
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
        kept_old: usize,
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
            self.source = editor.text();
            self.source_revision = Some(editor.revision);
        }
        let source_id = egui::Id::unique((ctx.viewport_id(), "script-source", &document.id));
        let owns = self.captured.is_some();
        let mut changed = false;
        if let Some((mut events, keys)) = self.captured.take() {
            if !document.read_only && ctx.memory(|memory| memory.has_focus(source_id)) {
                changed = self.edit(ctx, source_id, &mut events);
            }
            release_keys(ctx, (events, keys));
        }
        let palette = crate::theme::get(ctx);
        let mut intents = Vec::new();
        let run_key = owns
            && ctx.input_mut(|input| input.consume_key(egui::Modifiers::COMMAND, egui::Key::Enter));
        let id = egui::Id::unique((ctx.viewport_id(), "script_panel"));
        // Each width mode keeps its own stored width.
        let frame = egui::Frame::NONE.fill(palette.chrome());
        let frame = frame.inner_margin(egui::Margin::symmetric(10, 8));
        let frame = crate::panel_chrome::line_inside(frame, |m| m.left = -1);
        let (width, range) = state.width(ui.available_width());
        let panel = egui::Panel::right(id.with(state.maximized)).frame(frame);
        let panel = panel.resizable(!state.maximized).default_size(width);
        let panel = panel.size_range(range);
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
                    if run.clicked() || run_key || state.run_due() {
                        let source = self.source.clone();
                        intents.push(Intent::Run { source });
                    }
                });
            });
            ui.separator();
            ui.horizontal_wrapped(|ui| {
                if let Some((note, discard)) = state.notice() {
                    ui.label(egui::RichText::new(note).color(palette.amber()));
                    if discard.is_some_and(|label| ui.button(label).clicked()) {
                        intents.push(Intent::Discard);
                    }
                }
                let copy =
                    (ui.button("Make a copy")).on_hover_text("an editable copy in your library");
                if copy.clicked() {
                    let new_id = copy_id(&document.id, entries);
                    intents.push(Intent::MakeCopy { new_id });
                }
            });
            ui.separator();
            let footer = editor.diagnostics.as_ref().map_or(28.0, |_| 110.0);
            egui::ScrollArea::both()
                .id_salt("script-editor-source")
                .max_height((ui.available_height() - footer).max(40.0))
                .show(ui, |ui| {
                    if self.source_field(ui, document, source_id, changed) {
                        // A refused edit restores the document's text.
                        self.source_revision = None;
                        let source = self.source.clone();
                        let actions = vec![ScriptEditorAction::Type { source }];
                        intents.push(Intent::Requests { actions });
                    }
                });
            ui.separator();
            if let Some(error) = &editor.diagnostics {
                egui::ScrollArea::vertical()
                    .id_salt("script-editor-diagnostics")
                    .max_height(80.0)
                    .show(ui, |ui| ui.colored_label(palette.sell(), error));
            }
            ui.label(state.footer(kept_old));
        });
        crate::dock::note_panel(ctx, id, shown.response.rect);
        let (viewport, pass) = (ctx.viewport_id(), ctx.cumulative_pass_nr());
        self.painted = Some((viewport, pass, shown.response, source_id));
        if owns {
            drop(hold_keys(ctx));
        }
        if editor.validation_pending() || !self.later.is_empty() {
            ctx.request_repaint_after(std::time::Duration::from_millis(50));
        }
        for intent in intents {
            session.update(intent);
        }
    }

    /// Answer the source's own keys, leaving in `events` what its text field
    /// reads this frame; whether the text changed. Each key is one undo step.
    fn edit(&mut self, ctx: &egui::Context, id: egui::Id, events: &mut Vec<egui::Event>) -> bool {
        let (keys, later) = take_keys(events, edit_key);
        self.later = later;
        let mut field = egui::TextEdit::load_state(ctx, id).unwrap_or_default();
        let range = field.cursor.char_range().unwrap_or_default();
        let (anchor, cursor) = (range.secondary.index.0, range.primary.index.0);
        let steps = press_all(&self.source, Selection { anchor, cursor }, &keys);
        let changed = !steps.is_empty();
        let (mut undoer, now) = (field.undoer(), ctx.input(|input| input.time));
        for (at, text) in steps {
            let range = CCursorRange::two(CCursor::new(at.anchor), CCursor::new(at.cursor));
            field.cursor.set_char_range(Some(range));
            self.source.clone_from(&text);
            undoer.feed_state(now, &(range, text.clone()));
            undoer.add_undo(&(range, text));
        }
        if changed {
            field.set_undoer(undoer);
            field.store(ctx, id);
        }
        changed
    }

    /// The coloured source, `edited` by a key this frame; whether its text changed.
    fn source_field(
        &mut self,
        ui: &mut egui::Ui,
        document: &ScriptDocument,
        id: egui::Id,
        edited: bool,
    ) -> bool {
        let (colours, coloured) = (&mut self.colours, &mut self.coloured);
        let mut layouter = |ui: &egui::Ui, text: &dyn egui::TextBuffer, width: f32| {
            let font = egui::TextStyle::Monospace.resolve(ui.style());
            let laid = coloured.sections.first();
            let same = coloured.wrap.max_width == width
                && laid.is_some_and(|section| section.format.font_id == font);
            if colours.follow(&document.id, text.as_str(), ui.visuals().dark_mode) || !same {
                *coloured = LayoutJob::default();
                coloured.wrap.max_width = width;
                for (range, [r, g, b]) in colours.pieces().iter().cloned() {
                    let colour = egui::Color32::from_rgb(r, g, b);
                    let format = TextFormat::simple(font.clone(), colour);
                    coloured.append(&text.as_str()[range], 0.0, format);
                }
            }
            ui.fonts_mut(|fonts| fonts.layout_job(coloured.clone()))
        };
        let mut readonly = document.source.as_str();
        let buffer: &mut dyn egui::TextBuffer = if document.read_only {
            &mut readonly
        } else {
            &mut self.source
        };
        let shown = (egui::TextEdit::multiline(buffer).id(id).code_editor())
            .desired_rows(24)
            .desired_width(f32::INFINITY)
            .layouter(&mut layouter)
            .show(ui);
        if edited && let Some(range) = shown.cursor_range {
            let cursor = shown.galley.pos_from_cursor(range.primary);
            ui.scroll_to_rect(cursor.translate(shown.galley_pos.to_vec2()), None);
        }
        edited || shown.response.response.changed()
    }
}

/// The key the source answers itself; any other is its text field's.
fn edit_key(event: &egui::Event) -> Option<EditKey> {
    match event {
        egui::Event::Text(text) => (text == "}").then_some(EditKey::CloseBrace),
        egui::Event::Key {
            key,
            pressed: true,
            modifiers: held,
            ..
        } => EditKey::chord(key.name(), held.shift, held.command, held.alt),
        _ => None,
    }
}

/// Paint the open script's panel after the dock, before the chart takes the
/// rest, and answer what it asked for.
pub(crate) fn draw_panel(
    surface: &mut ScriptEditorSurface,
    ui: &mut egui::Ui,
    entries: &[ScriptEntry],
    kept_old: usize,
) -> SurfaceResponse {
    let mut response = SurfaceResponse::default();
    surface.with_updates(
        |effect| response.merge(effect),
        |view, session| view.panel(session, ui, entries, kept_old),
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
