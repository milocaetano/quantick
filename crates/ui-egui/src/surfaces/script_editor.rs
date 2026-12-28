//! The script panel right of the chart, and its app-owned background compiler
//! handle. It paints after the dock, so the chart keeps what is left.
use super::SurfaceResponse;
use crate::widgets::{HeldKeys, accent_button, hold_keys, release_keys};
use eframe::egui;
use egui::text::{CCursor, CCursorRange, LayoutJob, TextFormat};
use egui_phosphor::regular as icons;
use quantick_session::close_queue::CloseAnswer;
use quantick_session::prompt::Prompt;
use quantick_stores::script_editor::copy_id;
use quantick_stores::script_library::{
    MAX_SOURCE_BYTES, ScriptDocument, ScriptEditorAction, ScriptEntry,
};
use quantick_ui_model::UpdateSession;
use quantick_ui_model::code_edit::{EditKey, Selection, press_all, take_keys};
use quantick_ui_model::script_editor::{Charts, Effect, Intent, Model, State, owns_keys};
use quantick_ui_model::script_editor_host::CompileResult;
use quantick_ui_model::script_problems::{Problems, Step};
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
    /// The script `source` is of.
    source_of: String,
    /// The built-in the trader typed at: the row that says why is lit.
    pub lit: Option<String>,
    colours: SourceColours,
    /// The source's layout, in its colours.
    coloured: LayoutJob,
    /// The keys taken this frame, for the panel to read.
    captured: Option<HeldKeys>,
    pub windows: egui::ViewportIdMap<Window>,
}
/// What one market window keeps of the panel from one of its frames to the next.
#[derive(Default)]
pub(crate) struct Window {
    /// The characters a clicked problem selects next frame.
    goto: Option<std::ops::Range<usize>>,
    /// Keys left for the next frame, so that they act in the order typed.
    later: Vec<egui::Event>,
    painted: Option<Painted>,
    /// The source field it last painted.
    source: Option<egui::Id>,
    /// The question's button the keyboard was given to.
    asked: Option<usize>,
    /// The question's button that has the keyboard, painted in the accent.
    answering: Option<usize>,
    /// Enter or Space pressed a button and is still down: its repeats press
    /// nothing else.
    holding: bool,
    /// The window's own question took the keyboard from the panel.
    behind: bool,
    /// The mouse went down on a button of the panel and is not up yet.
    pressing: bool,
    /// It went up with the pointer off the panel, so it pressed nothing.
    dragged_out: bool,
}
/// The panel as last painted.
struct Painted {
    pass: u64,
    panel: egui::Response,
    /// Its widgets, resize edge included, by their order in the panel's layer.
    widgets: std::ops::Range<usize>,
    /// Whether one of them held the focus.
    focused: bool,
}
impl super::View<Model> for View {
    fn capture_keyboard(&mut self, state: &State, ctx: &egui::Context) {
        // Keys no panel read last frame are stale, never replayed.
        self.captured = None;
        let window = self.window(ctx);
        let mut events = std::mem::take(&mut window.later);
        let Some(painted) = &window.painted else {
            return;
        };
        let panel = &painted.panel;
        let on_screen =
            state.editor().document.is_some() && painted.pass + 1 >= ctx.cumulative_pass_nr();
        // egui drops the focus on Esc before this runs; that Esc is the panel's.
        let focused = focused_among(ctx, panel.layer_id, &painted.widgets)
            .or(painted.focused.then_some(true));
        let at = ctx.input(|input| input.pointer.latest_pos());
        let over = at.is_some_and(|at| panel.rect.contains(at));
        let top = at.and_then(|at| ctx.layer_id_at(at));
        let covered = top.is_some_and(|top| top != panel.layer_id);
        let owned = owns_keys(on_screen, state.asking(), focused, over, covered);
        if window.presses_button_here(ctx, on_screen) || owned {
            let (typed, keys) = hold_keys(ctx);
            // The kill switch fires while typing, and its Ctrl+K never edits.
            let (kill, typed): (Vec<_>, Vec<_>) = typed.into_iter().partition(trips_kill);
            ctx.input_mut(|input| input.events.extend(kill));
            events.extend(typed);
            self.captured = Some((events, keys));
        } else if ctx.input(|input| input.events.iter().any(releases_button)) {
            window.holding = false;
        }
    }
}

impl Window {
    /// Whether this frame holds a press on a button of the panel, which keeps
    /// the keys until it ends, wherever the pointer goes: one slow frame may
    /// hold the click, the move away and a key.
    fn presses_button_here(&mut self, ctx: &egui::Context, on_screen: bool) -> bool {
        let Some(painted) = self.painted.as_ref().filter(|_| on_screen) else {
            (self.pressing, self.dragged_out) = (false, false);
            return false;
        };
        let (layer, panel) = (painted.panel.layer_id, painted.panel.rect);
        let presses: Vec<_> = ctx.input(|input| {
            let presses = input.events.iter().filter_map(|event| match event {
                egui::Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Primary,
                    pressed,
                    ..
                } => Some((*pos, *pressed)),
                _ => None,
            });
            presses.collect()
        });
        let (at, down) =
            ctx.input(|input| (input.pointer.latest_pos(), input.pointer.primary_down()));
        let on_panel = |at| panel.contains(at) && ctx.layer_id_at(at) == Some(layer);
        let on_button = |at| {
            // The panel's edge and the scroll bars are dragged on purpose.
            let clicks = |widget: &egui::WidgetRect| {
                let sense = widget.sense;
                let button = sense.senses_click() && !sense.senses_drag();
                widget.enabled && button && widget.interact_rect.contains(at)
            };
            let hit = |last: &egui::ViewportState| {
                let widgets = last.prev_pass.widgets.get_layer(layer).enumerate();
                let mut own = widgets.filter(|(order, _)| painted.widgets.contains(order));
                own.any(|(_, widget)| clicks(widget))
            };
            on_panel(at) && ctx.viewport(hit)
        };
        self.pressing &= down || !presses.is_empty();
        let mut held = self.pressing;
        for (press, down) in presses {
            self.dragged_out |= self.pressing && !down && !at.is_some_and(on_panel);
            self.pressing = down && on_button(press);
            held |= self.pressing;
        }
        held
    }
}

impl View {
    fn window(&mut self, ctx: &egui::Context) -> &mut Window {
        self.windows.entry(ctx.viewport_id()).or_default()
    }
    /// Note whether the window's own question is up, over the script when
    /// `script`. The source has the keyboard again once it leaves, whichever
    /// way it was answered.
    pub fn window_asks(&mut self, state: &State, ctx: &egui::Context, asking: bool, script: bool) {
        let window = self.window(ctx);
        if asking {
            window.behind |= script || window.painted.as_ref().is_some_and(|last| last.focused);
        } else if std::mem::take(&mut window.behind)
            && let Some(document) = &state.editor().document
        {
            let source = source_id(ctx.viewport_id(), &document.id);
            ctx.memory_mut(|memory| memory.request_focus(source));
        }
    }
    /// Another dialog's question takes the place of the panel's, and the
    /// keyboard with it.
    pub fn give_way(&mut self, ctx: &egui::Context) {
        let window = self.window(ctx);
        window.asked = None;
        if let Some(painted) = &mut window.painted {
            painted.focused = false;
        }
        ctx.memory_mut(|memory| memory.focused().map(|id| memory.surrender_focus(id)));
    }
    /// Forget every window but the `open` ones.
    pub fn keep_windows(&mut self, open: &[egui::ViewportId]) {
        self.windows.retain(|id, _| open.contains(id));
    }
    fn panel(
        &mut self,
        session: &mut UpdateSession<'_, Model>,
        ui: &mut egui::Ui,
        entries: &[ScriptEntry],
        charts: Charts,
    ) {
        let ctx = &ui.ctx().clone();
        let state = session.state();
        let editor = state.editor();
        let Some(document) = editor.document.as_ref() else {
            self.source.clear();
            self.source_revision = None;
            self.source_of.clear();
            self.window(ctx).asked = None;
            return;
        };
        if self.source_revision != Some(editor.revision) {
            let text = editor.text();
            let same = self.source_of == document.id && self.source != text;
            // A refused edit is over the size cap: no step to go back to.
            if same && self.source.len() <= MAX_SOURCE_BYTES {
                self.keep_for_undo(ctx, &document.id);
            }
            self.source = text;
            self.source_revision = Some(editor.revision);
            self.source_of.clone_from(&document.id);
        }
        let source_id = source_id(ctx.viewport_id(), &document.id);
        let question = state.question(charts);
        let owns = self.captured.is_some();
        let let_go = self.let_go(ctx);
        if question.is_none() {
            self.keep_focus(ctx, source_id, let_go, false);
        }
        let mut changed = false;
        if let Some((mut events, keys)) = self.captured.take() {
            self.window(ctx).drop_repeats(&mut events);
            if !document.read_only && ctx.memory(|memory| memory.has_focus(source_id)) {
                changed = self.edit(ctx, source_id, &mut events);
            }
            release_keys(ctx, (events, keys));
        }
        let palette = crate::theme::get(ctx);
        let mut intents = Vec::new();
        let command = |key| {
            let pressed =
                owns && ctx.input_mut(|input| input.consume_key(egui::Modifiers::COMMAND, key));
            pressed && question.is_none()
        };
        let (run_key, save_key) = (command(egui::Key::Enter), command(egui::Key::S));
        // A question that moves its first button takes no press meant for the
        // one before.
        let start = question.as_ref().and_then(|question| question.enter);
        let moved = self.window(ctx).asked != start;
        if moved && start.is_some() {
            ctx.input_mut(|input| input.events.retain(|event| !presses_button(event)));
        }
        if owns
            && ctx.memory(|memory| memory.has_focus(source_id))
            && let Some(step) = problem_step(ctx)
        {
            let field = egui::TextEdit::load_state(ctx, source_id).unwrap_or_default();
            let range = field.cursor.char_range().unwrap_or_default();
            let at = range.primary.index.0.min(range.secondary.index.0);
            self.window(ctx).goto = state.problems().jump(&self.source, at, step);
        }
        let id = egui::Id::unique((ctx.viewport_id(), "script_panel"));
        // Each width mode keeps its own stored width.
        let frame = egui::Frame::NONE.fill(palette.chrome());
        let frame = frame.inner_margin(egui::Margin::symmetric(10, 8));
        let frame = crate::panel_chrome::line_inside(frame, |m| m.left = -1);
        let (width, range) = state.width(ui.available_width());
        let panel = egui::Panel::right(id.with(state.maximized)).frame(frame);
        let panel = panel.resizable(!state.maximized).default_size(width);
        let panel = panel.size_range(range);
        let layer = ui.layer_id();
        let count = || ctx.viewport(|now| now.this_pass.widgets.get_layer(layer).count());
        let first = count();
        let shown = panel.show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let close = ui.small_button("×").on_hover_text("close the script panel");
                    intents.extend(close.clicked().then_some(Intent::Close));
                    let (glyph, hover) = if state.maximized {
                        (icons::CORNERS_IN, "give the chart its width back")
                    } else {
                        (icons::CORNERS_OUT, "widen the panel over the chart")
                    };
                    let toggle = ui.small_button(glyph).on_hover_text(hover);
                    intents.extend(toggle.clicked().then_some(Intent::ToggleMaximized));
                    let (label, hover) = if document.read_only {
                        ("Add to chart".to_owned(), "add to the chart (Ctrl+Enter)")
                    } else {
                        let label = format!("{} Run", icons::PLAY);
                        (label, "save and run on the chart (Ctrl+Enter)")
                    };
                    let run = ui.button(label).on_hover_text(hover);
                    intents.extend((run.clicked() || run_key).then_some(Intent::Run));
                    intents.extend(state.run_due().then_some(Intent::Checked));
                    if !document.read_only {
                        let hover = state.save_hover(charts);
                        let save = if editor.unsaved().is_some() {
                            accent_button(&palette, "Save")
                        } else {
                            egui::Button::new("Save")
                        };
                        let save = ui.add_enabled(editor.unsaved().is_some(), save);
                        let save = save.on_hover_text(&hover).on_disabled_hover_text(&hover);
                        intents.extend((save.clicked() || save_key).then_some(Intent::Save));
                    }
                    ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                        // The name shortens before the dot leaves.
                        let dot = egui::RichText::new(icons::DOT).color(palette.amber());
                        let dot = editor.unsaved().map(|_| dot);
                        let room = dot.as_ref().map_or(0.0, |_| 20.0);
                        let name = egui::RichText::new(state.name()).strong();
                        ui.scope(|ui| {
                            ui.set_max_width((ui.available_width() - room).max(0.0));
                            ui.add(egui::Label::new(name).truncate());
                        });
                        if let Some(dot) = dot {
                            ui.label(dot).on_hover_text("Edits not saved");
                        }
                    });
                });
            });
            ui.separator();
            if let Some(question) = &question {
                let escape = ctx
                    .input_mut(|input| input.consume_key(egui::Modifiers::NONE, egui::Key::Escape));
                let chosen = self.ask(ui, question, moved);
                let chosen = if escape {
                    Some(question.escape)
                } else {
                    chosen
                };
                intents.extend(chosen.map(|at| Intent::Leave(CloseAnswer::BUTTONS[at])));
            } else {
                ui.horizontal_wrapped(|ui| {
                    if let Some((note, discard)) = state.notice() {
                        let mut note = egui::RichText::new(note).color(palette.amber());
                        if self.lit.as_ref() == Some(&document.id) {
                            note =
                                note.background_color(crate::theme::active_tint(palette.amber()));
                        }
                        ui.label(note);
                        let discard = discard.filter(|label| ui.button(*label).clicked());
                        intents.extend(discard.map(|_| Intent::Discard));
                    }
                    let copy = (ui.button("Make a copy"))
                        .on_hover_text("an editable copy in your library");
                    let new_id = copy.clicked().then(|| copy_id(&document.id, entries));
                    intents.extend(new_id.map(|new_id| Intent::MakeCopy { new_id }));
                });
            }
            ui.separator();
            let rows = state.problems().rows();
            let footer = if rows.is_empty() { 28.0 } else { 110.0 };
            egui::ScrollArea::both()
                .id_salt("script-editor-source")
                .max_height((ui.available_height() - footer).max(40.0))
                .show(ui, |ui| {
                    let typed =
                        self.source_field(ui, document, (source_id, state.problems()), changed);
                    if typed && document.read_only {
                        self.lit = Some(document.id.clone());
                    } else if typed {
                        // A refused edit restores the document's text.
                        self.source_revision = None;
                        let source = self.source.clone();
                        let actions = vec![ScriptEditorAction::Type { source }];
                        intents.push(Intent::Requests { actions });
                    }
                });
            ui.separator();
            let tones = [palette.amber(), palette.sell()];
            egui::ScrollArea::vertical()
                .id_salt("script-editor-diagnostics")
                .max_height(80.0)
                .show(ui, |ui| {
                    for (index, row) in rows.iter().enumerate() {
                        let text =
                            egui::RichText::new(&row.text).color(tones[usize::from(row.error)]);
                        let label = egui::Label::new(text).sense(egui::Sense::click());
                        if ui.add(label).clicked() {
                            self.window(ctx).goto = state.problems().caret(index, &self.source);
                        }
                    }
                });
            ui.label(state.footer(charts));
        });
        crate::dock::note_panel(ctx, id, shown.response.rect);
        let widgets = first..count();
        let pressed = ctx.input(|input| input.events.iter().any(presses_button));
        let window = self.window(ctx);
        // Every button gives the keyboard back to the source, and so does a
        // question that left; its own buttons keep it while it stands.
        let acted = intents.iter().any(Intent::from_a_button);
        let closes = intents.iter().any(|intent| matches!(intent, Intent::Close));
        let dragged_out = std::mem::take(&mut window.dragged_out)
            && ctx.memory(|memory| memory.focused().is_none());
        window.holding |= (acted || closes) && pressed;
        if start.is_none() && (acted || dragged_out || window.asked.is_some()) {
            ctx.memory_mut(|memory| memory.request_focus(source_id));
        } else if start.is_none() {
            self.keep_focus(ctx, source_id, let_go, true);
        }
        let window = self.window(ctx);
        window.asked = start;
        window.painted = Some(Painted {
            pass: ctx.cumulative_pass_nr(),
            panel: shown.response,
            focused: focused_among(ctx, layer, &widgets) == Some(true),
            widgets,
        });
        let waiting = !window.later.is_empty() || window.goto.is_some();
        if owns {
            drop(hold_keys(ctx));
        }
        if editor.validation_pending() || waiting {
            ctx.request_repaint_after(std::time::Duration::from_millis(50));
        }
        for intent in intents {
            session.update(intent);
        }
    }

    /// Whether the trader may move the keyboard out of the panel: Esc, Tab
    /// or the pointer.
    fn let_go(&self, ctx: &egui::Context) -> bool {
        let leaves = |event: &egui::Event| {
            matches!(
                event,
                egui::Event::Key {
                    key: egui::Key::Escape | egui::Key::Tab,
                    pressed: true,
                    ..
                }
            )
        };
        let typed = self.captured.as_ref();
        typed.is_some_and(|(events, _)| events.iter().any(leaves))
            || ctx.input(|input| input.pointer.any_pressed() || input.pointer.any_released())
    }

    /// Give the source the keyboard when the control that had it is gone or
    /// dimmed, or was another script's source: unless the trader `let_go`, no
    /// order key passes for it. Asked before the panel paints and after.
    fn keep_focus(&mut self, ctx: &egui::Context, source: egui::Id, let_go: bool, after: bool) {
        let window = self.window(ctx);
        let before = window.source.replace(source);
        let last = window.painted.as_ref();
        let last = last.filter(|last| last.pass + 1 >= ctx.cumulative_pass_nr());
        let lost = match ctx.memory(|memory| memory.focused()) {
            None => last.is_some_and(|last| last.focused) && !let_go,
            Some(id) if before == Some(id) && id != source => true,
            // The pass ends without it: egui drops the focus then.
            Some(id) => {
                let unpainted = ctx.viewport(|now| now.this_pass.widgets.order(id).is_none());
                let ours = last.is_some_and(|last| {
                    focused_among(ctx, last.panel.layer_id, &last.widgets) == Some(true)
                });
                after && unpainted && ours && !let_go
            }
        };
        if lost {
            ctx.memory_mut(|memory| memory.request_focus(source));
        }
    }

    /// The text something else is about to replace, one step of undo back in
    /// every window: a discard, or an agent's new source.
    fn keep_for_undo(&self, ctx: &egui::Context, script: &str) {
        for window in self.windows.keys() {
            let id = source_id(*window, script);
            let mut field = egui::TextEdit::load_state(ctx, id).unwrap_or_default();
            let range = field.cursor.char_range().unwrap_or_default();
            let mut undoer = field.undoer();
            undoer.add_undo(&(range, self.source.clone()));
            field.set_undoer(undoer);
            field.store(ctx, id);
        }
    }

    /// The close question and its answers; the button pressed. It has the
    /// keyboard while it stands: nothing outside the panel takes it.
    fn ask(&mut self, ui: &mut egui::Ui, question: &Prompt, moved: bool) -> Option<usize> {
        let ctx = &ui.ctx().clone();
        let palette = crate::theme::get(ctx);
        ui.label(egui::RichText::new(&question.title).strong());
        if !question.body.is_empty() {
            ui.label(&question.body);
        }
        if let Some(note) = &question.note {
            ui.label(egui::RichText::new(note).color(palette.amber()));
        }
        let (mut chosen, mut start, mut answering) = (None, None, None);
        let accented = self.window(ctx).answering.filter(|_| !moved);
        let accented = accented.or(question.enter);
        ui.horizontal_wrapped(|ui| {
            for (at, label) in question.buttons.iter().enumerate() {
                let button = if Some(at) == accented {
                    accent_button(&palette, label)
                } else {
                    egui::Button::new(label.as_str())
                };
                let button = ui.add(button);
                chosen = chosen.or(button.clicked().then_some(at));
                answering = answering.or(button.has_focus().then_some(at));
                start = start.or((Some(at) == question.enter).then_some(button.id));
            }
        });
        let window = self.window(ctx);
        if window.answering != answering {
            window.answering = answering;
            ctx.request_repaint();
        }
        let painted = window.painted.as_ref();
        let inside = painted.is_some_and(|last| {
            focused_among(ctx, last.panel.layer_id, &last.widgets) == Some(true)
        });
        if let Some(start) = start.filter(|_| moved || !inside) {
            ctx.memory_mut(|memory| memory.request_focus(start));
        }
        chosen
    }

    /// Answer the source's own keys, leaving in `events` what its text field
    /// reads this frame; whether the text changed. Each key is one undo step.
    fn edit(&mut self, ctx: &egui::Context, id: egui::Id, events: &mut Vec<egui::Event>) -> bool {
        let (keys, later) = take_keys(events, edit_key);
        self.window(ctx).later = later;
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

    /// The coloured source with its problems underlined, `edited` by a key
    /// this frame; whether its text changed.
    fn source_field(
        &mut self,
        ui: &mut egui::Ui,
        document: &ScriptDocument,
        (id, problems): (egui::Id, &Problems),
        edited: bool,
    ) -> bool {
        let goto = self.window(ui.ctx()).goto.take();
        let scroll = edited || goto.is_some();
        if let Some(span) = goto {
            let mut field = egui::TextEdit::load_state(ui.ctx(), id).unwrap_or_default();
            let range = CCursorRange::two(CCursor::new(span.start), CCursor::new(span.end));
            field.cursor.set_char_range(Some(range));
            field.store(ui.ctx(), id);
            ui.memory_mut(|memory| memory.request_focus(id));
        }
        let (colours, coloured) = (&mut self.colours, &mut self.coloured);
        let mut layouter = |ui: &egui::Ui, text: &dyn egui::TextBuffer, width: f32| {
            let font = egui::TextStyle::Monospace.resolve(ui.style());
            let laid = coloured.sections.first();
            let same = coloured.wrap.max_width == width
                && laid.is_some_and(|section| section.format.font_id == font);
            let (dark, marks) = (ui.visuals().dark_mode, problems.marks(text.as_str()));
            if colours.follow(&document.id, text.as_str(), dark, marks) || !same {
                *coloured = LayoutJob::default();
                coloured.wrap.max_width = width;
                let rgb = |[r, g, b]: [u8; 3]| egui::Color32::from_rgb(r, g, b);
                for (range, colour, line) in colours.pieces().iter().cloned() {
                    let mut format = TextFormat::simple(font.clone(), rgb(colour));
                    format.underline = line.map_or_else(Default::default, |c| (1.5, rgb(c)).into());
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
        if scroll && let Some(range) = shown.cursor_range {
            let cursor = shown.galley.pos_from_cursor(range.primary);
            ui.scroll_to_rect(cursor.translate(shown.galley_pos.to_vec2()), None);
        }
        let (response, galley) = (&shown.response.response, &shown.galley);
        // The character under the pointer: the one left of the nearest cursor
        // when the pointer is left of that cursor.
        let under = |p: egui::Pos2| {
            let p = p - shown.galley_pos;
            let at = galley.cursor_from_pos(p);
            (at.index.0).checked_sub(usize::from(galley.pos_from_cursor(at).min.x > p.x))
        };
        let at = response.hover_pos().and_then(under);
        if let Some(message) = at.and_then(|at| problems.hover(galley.text(), at)) {
            response.clone().on_hover_text_at_pointer(message);
        }
        edited || response.changed()
    }
}

impl Window {
    /// Drop the repeats of the Enter or Space that pressed a button, until it
    /// is released.
    fn drop_repeats(&mut self, events: &mut Vec<egui::Event>) {
        events.retain(|event| {
            let pressed = presses_button(event);
            let dropped = self.holding && (pressed || *event == egui::Event::Text(" ".into()));
            self.holding &= !releases_button(event);
            !dropped
        });
    }
}

/// Enter or Space down: what presses the button that has the focus.
fn presses_button(event: &egui::Event) -> bool {
    matches!(
        event,
        egui::Event::Key {
            key: egui::Key::Enter | egui::Key::Space,
            pressed: true,
            ..
        }
    )
}

/// Enter or Space up.
fn releases_button(event: &egui::Event) -> bool {
    matches!(
        event,
        egui::Event::Key {
            key: egui::Key::Enter | egui::Key::Space,
            pressed: false,
            ..
        }
    )
}

/// The source field of `script` in `window`; its state holds the undo steps.
fn source_id(window: egui::ViewportId, script: &str) -> egui::Id {
    egui::Id::unique((window, "script-source", script))
}

/// Whether the focused widget is one of `widgets` in `layer`, this pass or the
/// last; `None` when nothing is focused.
fn focused_among(
    ctx: &egui::Context,
    layer: egui::LayerId,
    widgets: &std::ops::Range<usize>,
) -> Option<bool> {
    let id = ctx.memory(|memory| memory.focused())?;
    let order = ctx.viewport(|now| {
        let order = now.this_pass.widgets.order(id);
        order.or_else(|| now.prev_pass.widgets.order(id))
    });
    Some(order.is_some_and(|(on, at)| on == layer && widgets.contains(&at)))
}

/// The jump F8 or Shift+F8 asks for, its key taken.
fn problem_step(ctx: &egui::Context) -> Option<Step> {
    ctx.input_mut(|input| {
        if input.consume_key(egui::Modifiers::SHIFT, egui::Key::F8) {
            Some(Step::Previous)
        } else {
            (input.consume_key(egui::Modifiers::NONE, egui::Key::F8)).then_some(Step::Next)
        }
    })
}

/// The kill switch key, which the panel leaves to the app.
fn trips_kill(event: &egui::Event) -> bool {
    let kill = crate::app::PAPER_KILL_SHORTCUT;
    matches!(event, egui::Event::Key { key, pressed: true, modifiers, .. }
        if *key == kill.logical_key && modifiers.matches_logically(kill.modifiers))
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
    charts: Charts,
) -> SurfaceResponse {
    let mut response = SurfaceResponse::default();
    surface.with_updates(
        |effect| response.merge(effect),
        |view, session| view.panel(session, ui, entries, charts),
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
