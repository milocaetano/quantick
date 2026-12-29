//! The indicator settings dialog, generated from [`InputSpec`]s.
//!
//! Every widget the user sees maps to exactly one spec variant — the crate
//! declares, the app renders, nothing is hand-tailored per indicator. A
//! numeric input that declares both `minval` and `maxval` renders as a
//! slider; dragging any widget previews the draft live through the worker
//! (construct anew → replace → replay, the same path Apply takes), so a
//! running indicator never observes a value changing mid-stream — and the
//! dialog stays open, because tuning is a nudge-and-look loop (audit M2).
//! Apply is still the only commit: a preview never touches the state file,
//! and Close reverts the chart to the last committed values.

use eframe::egui;
use egui_phosphor::regular as icons;
use quantick_chart::{InputSpec, InputValue, PlotSpec, Rgba8, SourceId};
use quantick_engine::civil::{fmt_time_of_day, parse_time_of_day};

use crate::indicator_style::{MAX_PLOT_WIDTH_PX, MIN_PLOT_WIDTH_PX, ResolvedPlot, StyleOverride};
use crate::theme;

/// Width of a numeric input with no declared range, in pixels. Wide enough to
/// look like a box you can type into and to hold a five-figure value.
const NUMBER_FIELD_WIDTH_PX: f32 = 72.0;
/// Size of the line preview at the end of a Style row, in pixels: long enough
/// to read a width from, one text line tall so the row does not grow.
const PLOT_PREVIEW_SIZE: egui::Vec2 = egui::vec2(44.0, 16.0);
/// How much of its colour a switched-off plot's preview keeps — enough to
/// still be a line, faded enough to read as off, matching the legend dot.
const PREVIEW_OFF_FADE: f32 = 0.4;
/// Width the preview draws a switched-off plot at: a hairline, because the
/// number beside it describes a line nobody is drawing.
const PREVIEW_OFF_WIDTH_PX: f32 = 1.0;
/// Drag sensitivity of a plot's width, in pixels per pointer pixel. The whole
/// usable range is eight pixels wide, so a 1:1 drag would cross it in a flick.
const PLOT_WIDTH_DRAG_SPEED: f64 = 0.02;

/// Width of the preset-name field, in pixels — room for a MAX_NAME_LEN-ish
/// name without pushing the save button off the row.
const PRESET_NAME_FIELD_WIDTH_PX: f32 = 110.0;

use quantick_ui_model::UpdateSession;
use quantick_ui_model::indicator_settings::{
    DEFAULT_PRESET, Intent, Model, NumericControl, NumericInput, SettingsOutcome, close_words,
    row_order,
};
pub(crate) use quantick_ui_model::indicator_settings::{
    DISPLAY_SECTION, SettingsTab, split_section,
};
use quantick_ui_model::number_field::{ShownNumber, field_hover};

/// Paint native widgets against the registered owner's readonly projection.
/// The caller settles the final outcome after all native precedence is known.
pub(crate) fn draw(
    ctx: &egui::Context,
    session: &mut UpdateSession<'_, Model>,
    specs: &[InputSpec],
    plots: &[PlotSpec],
    style: &mut StyleOverride,
    presets: Option<&[String]>,
) -> Intent {
    let palette = theme::get(ctx);
    let mut outcome = SettingsOutcome::Open;
    let mut open = true;
    let mut changed = false;
    let mut style_changed = false;
    let Some(dialog) = session.state().dialog() else {
        // The editor resolved before this draw; if it did not, nothing paints.
        return Intent::FinishPaint {
            changed: false,
            style_changed: false,
            outcome: SettingsOutcome::Open,
            window_closed: false,
            escape: false,
        };
    };
    let previewed = dialog.previewed;
    let slot_id = dialog.target.slot.0;
    let has_style = !plots.is_empty();
    let muted = palette.text_muted();
    let window = egui::Window::new(format!("Settings — {}", dialog.title));
    let id = egui::Id::unique(("indicator-settings", slot_id));
    crate::popup::centred(window, id, ctx)
        .open(&mut open)
        .collapsible(false)
        .resizable(false)
        .show(ctx, |ui| {
            if has_style {
                ui.horizontal(|ui| {
                    for tab in [SettingsTab::Inputs, SettingsTab::Style] {
                        let label = match tab {
                            SettingsTab::Inputs => "Inputs",
                            SettingsTab::Style => "Style",
                        };
                        if ui
                            .selectable_label(
                                session
                                    .state()
                                    .dialog()
                                    .is_some_and(|dialog| dialog.tab == tab),
                                label,
                            )
                            .clicked()
                        {
                            session.update(Intent::SelectTab(tab));
                        }
                    }
                });
                ui.separator();
            }
            if session
                .state()
                .dialog()
                .is_some_and(|dialog| dialog.tab == SettingsTab::Style)
            {
                style_changed = draw_style(ui, plots, style);
                draw_buttons(ui, previewed, &mut outcome);
                return;
            }
            if let Some(names) = presets {
                let Some(dialog) = session.state().dialog() else {
                    return;
                };
                let mut name = dialog.preset_name_draft.clone();
                let label = &dialog.preset_label;
                preset_row(ui, slot_id, names, label, &mut name, &mut outcome);
                if session
                    .state()
                    .dialog()
                    .is_some_and(|dialog| name != dialog.preset_name_draft)
                {
                    session.update(Intent::EditPresetName(name));
                }
                ui.separator();
            }
            sections(
                ui,
                "indicator-settings-grid",
                2,
                specs,
                |ui, index, label| {
                    let Some((draft, committed)) = session.state().values_at(index) else {
                        return;
                    };
                    let mut value = draft.clone();
                    ui.label(label);
                    let snaps = egui::SliderClamping::Always;
                    changed |= input_row(ui, &specs[index], &mut value, committed, snaps);
                    if value != *draft {
                        session.update(Intent::EditInput { index, value });
                    }
                },
            );
            if specs.is_empty() {
                ui.label(egui::RichText::new("this indicator declares no settings").color(muted));
            }
            draw_buttons(ui, previewed, &mut outcome);
        });
    Intent::FinishPaint {
        changed,
        style_changed,
        outcome,
        window_closed: !open,
        // Read after fields have consumed Escape to cancel their own edits.
        escape: crate::popup::take_escape(ctx, id),
    }
}

/// A grid of `specs`, each under its section's heading; `row` paints one, by its
/// index and its title without the section.
pub(crate) fn sections(
    ui: &mut egui::Ui,
    id: &str,
    columns: usize,
    specs: &[InputSpec],
    mut row: impl FnMut(&mut egui::Ui, usize, &str),
) {
    let muted = theme::get(ui.ctx()).text_muted();
    egui::Grid::new(id)
        .num_columns(columns)
        .spacing([12.0, 8.0])
        .show(ui, |ui| {
            let mut current_section: Option<&str> = None;
            for &index in &row_order(specs) {
                let (section, label) = split_section(specs[index].title());
                if !section.is_empty() && current_section != Some(section) {
                    current_section = Some(section);
                    ui.label(egui::RichText::new(section).strong().color(muted));
                    ui.label("");
                    ui.end_row();
                }
                row(ui, index, label);
                ui.end_row();
            }
        });
}

/// The button row, shared by both tabs so the way out of the dialog is in the
/// same place whichever half you are on.
fn draw_buttons(ui: &mut egui::Ui, previewed: bool, outcome: &mut SettingsOutcome) {
    let palette = theme::get(ui.ctx());
    ui.separator();
    ui.horizontal(|ui| {
        if ui
            .button("Apply")
            .on_hover_text("apply and keep tuning - the dialog stays open")
            .clicked()
        {
            *outcome = SettingsOutcome::Apply;
        }
        let (close_label, close_hover) = close_words(previewed);
        if ui.button(close_label).on_hover_text(close_hover).clicked() {
            *outcome = SettingsOutcome::Close;
        }
        // Honesty about the gap between chart and disk: while a preview is
        // live, the chart shows values Apply has not committed yet.
        if previewed {
            ui.label(
                egui::RichText::new("previewing — Apply keeps, Discard reverts")
                    .color(palette.text_muted()),
            );
        }
    });
}

/// The Style tab: one row per declared plot — draw it, its colour, its width,
/// and a preview of the line those two produce.
///
/// Writes straight through to the app-side [`StyleOverride`] rather than into
/// a draft. Style needs no draft and no Apply: it is render-side, it costs a
/// repaint rather than a rebuild and a replay, and the chart already shows the
/// answer. Returns whether anything moved, which is all the caller needs to
/// know to write the state file.
fn draw_style(ui: &mut egui::Ui, plots: &[PlotSpec], style: &mut StyleOverride) -> bool {
    let mut changed = false;
    egui::Grid::new("indicator-style-grid")
        .num_columns(4)
        .spacing([10.0, 8.0])
        .show(ui, |ui| {
            for (index, spec) in plots.iter().enumerate() {
                let resolved = style.resolve(index, spec, None);
                let mut over = style.get(index);

                let mut visible = resolved.visible;
                if ui.checkbox(&mut visible, &spec.title).changed() {
                    // Recorded only when it differs from the declaration, so
                    // ticking a box back on leaves no override behind.
                    over.visible = (!visible).then_some(false);
                    changed = true;
                }

                let mut rgba = [
                    resolved.color.r,
                    resolved.color.g,
                    resolved.color.b,
                    resolved.color.a,
                ];
                if ui.color_edit_button_srgba_unmultiplied(&mut rgba).changed() {
                    over.color = Some(Rgba8::new(rgba[0], rgba[1], rgba[2], rgba[3]));
                    changed = true;
                }

                let mut width = resolved.width;
                if ui
                    .add(
                        egui::DragValue::new(&mut width)
                            .range(MIN_PLOT_WIDTH_PX..=MAX_PLOT_WIDTH_PX)
                            .speed(PLOT_WIDTH_DRAG_SPEED)
                            .suffix(" px"),
                    )
                    .on_hover_text("line width")
                    .changed()
                {
                    over.width = Some(width);
                    changed = true;
                }

                // What the two controls beside it add up to. A swatch alone
                // says nothing about width, and a number alone says nothing
                // about how thin 0.5 px looks over candles.
                draw_plot_preview(ui, style.resolve(index, spec, None), visible);
                style.set(index, over);
                ui.end_row();
            }
        });
    // The way back to the defaults: the surface's ink for a plot (its colour as
    // it arrives here), else its declared colour. Disabled with nothing to undo.
    ui.add_space(4.0);
    if ui
        .add_enabled(!style.is_default(), egui::Button::new("Reset style"))
        .on_hover_text("back to the default colours (the theme's, else the script's) and widths")
        .on_disabled_hover_text("already showing the defaults")
        .clicked()
    {
        style.clear();
        changed = true;
    }
    changed
}

/// A short line in the plot's resolved colour and width — greyed to a hairline
/// when the plot is switched off, because a preview of a line nobody is drawing
/// has to look like one.
fn draw_plot_preview(ui: &mut egui::Ui, resolved: ResolvedPlot, visible: bool) {
    let palette = theme::get(ui.ctx());
    let (rect, _) = ui.allocate_exact_size(PLOT_PREVIEW_SIZE, egui::Sense::hover());
    let color = crate::theme::unmultiplied(
        resolved.color.r,
        resolved.color.g,
        resolved.color.b,
        resolved.color.a,
    );
    let (color, width) = if visible {
        (color, resolved.width)
    } else {
        (
            palette.text_muted().gamma_multiply(PREVIEW_OFF_FADE),
            PREVIEW_OFF_WIDTH_PX,
        )
    };
    let prims = quantick_appearance::chrome_scene::line_swatch(
        crate::scene_painter::boxed(rect),
        width,
        crate::scene_painter::premultiplied(color),
    );
    crate::scene_painter::paint(ui.painter(), egui::Pos2::ZERO, &prims, &palette);
}

/// A numeric input the spec closed to a fixed set: a dropdown of exactly those
/// values, which is the only control that cannot produce one outside it.
fn number_options<T: NumericInput>(
    ui: &mut egui::Ui,
    salt: (&str, &str),
    current: &mut T,
    options: &[T],
) -> bool {
    let mut changed = false;
    egui::ComboBox::from_id_salt(salt)
        .selected_text(current.to_string())
        .show_ui(ui, |ui| {
            for option in options {
                changed |= ui
                    .selectable_value(current, *option, option.to_string())
                    .clicked();
            }
        });
    changed
}

/// The widget [`NumericControl::of`] chose for a numeric spec. `applied` is
/// the last committed value a slider's double-click snaps back to.
fn numeric_row<T: NumericInput + egui::emath::Numeric>(
    ui: &mut egui::Ui,
    spec: &InputSpec,
    salt: (&str, &str),
    current: &mut T,
    applied: Option<T>,
    clamping: egui::SliderClamping,
) -> bool {
    let shown = ShownNumber::default();
    let format = ui.style().number_formatter.clone();
    let show = |value: f64, decimals| shown.show(format.format(value, decimals));
    let typed = |text: &str| shown.typed(text);
    match NumericControl::of(spec) {
        Some(NumericControl::Options(options)) => number_options(ui, salt, current, options),
        Some(NumericControl::Slider { lo, hi, step }) => {
            let before = *current;
            let mut slider = egui::Slider::new(current, lo..=hi)
                .clamping(clamping)
                .custom_formatter(show)
                .custom_parser(typed);
            if let Some(step) = step {
                slider = slider.step_by(step);
            }
            let response = ui
                .add(slider)
                .on_hover_text("double-click: back to applied");
            if response.double_clicked()
                && let Some(applied) = applied
            {
                *current = applied;
                return true;
            }
            *current = current.kept_on_step(before, lo, step);
            *current != before
        }
        Some(NumericControl::Field { range, speed, hint }) => {
            let mut drag = egui::DragValue::new(current)
                .custom_formatter(show)
                .custom_parser(typed);
            if let Some(range) = range {
                drag = drag.range(range);
            }
            if let Some(speed) = speed {
                drag = drag.speed(speed);
            }
            let size = [NUMBER_FIELD_WIDTH_PX, ui.spacing().interact_size.y];
            let field = ui.add_sized(size, drag);
            field.on_hover_text(field_hover(hint)).changed()
        }
        None => false,
    }
}

/// The preset picker: "Default" (the declared defaults) plus every saved
/// setup for this indicator's kind, a name field and a save button.
/// Picking one is a *preview*, exactly like dragging a slider — Apply is
/// still the only commit, so browsing presets mid-session is free.
fn preset_row(
    ui: &mut egui::Ui,
    slot_id: u64,
    names: &[String],
    preset_label: &Option<String>,
    preset_name_draft: &mut String,
    outcome: &mut SettingsOutcome,
) {
    let asking = egui::Id::unique(("indicator-preset-delete", slot_id));
    let palette = theme::get(ui.ctx());
    ui.horizontal(|ui| {
        ui.label(
            egui::RichText::new("Preset")
                .strong()
                .color(palette.text_muted()),
        );
        egui::ComboBox::from_id_salt(("indicator-preset", slot_id))
            .selected_text(preset_label.as_deref().unwrap_or("custom"))
            .show_ui(ui, |ui| {
                if ui
                    .selectable_label(
                        preset_label.as_deref() == Some(DEFAULT_PRESET),
                        DEFAULT_PRESET,
                    )
                    .on_hover_text("the script's declared defaults")
                    .clicked()
                {
                    *outcome = SettingsOutcome::LoadPreset(None);
                }
                let right = egui::Layout::right_to_left(egui::Align::Center);
                for name in names {
                    ui.push_id(name, |ui| {
                        ui.horizontal(|ui| {
                            let selected = preset_label.as_deref() == Some(name.as_str());
                            let row = ui
                                .selectable_label(selected, name)
                                .on_hover_text("click previews; right-click deletes");
                            if row.clicked() {
                                *outcome = SettingsOutcome::LoadPreset(Some(name.clone()));
                            }
                            if row.secondary_clicked() {
                                crate::widgets::ask_delete(ui, asking.with(name), name);
                                ui.close();
                            }
                            ui.with_layout(right, |ui| {
                                let hover = format!("delete \"{name}\"");
                                if ui.small_button(icons::TRASH).on_hover_text(hover).clicked() {
                                    crate::widgets::ask_delete(ui, asking.with(name), name);
                                    ui.close();
                                }
                            });
                        });
                    });
                }
            });
        ui.add(
            egui::TextEdit::singleline(preset_name_draft)
                .desired_width(PRESET_NAME_FIELD_WIDTH_PX)
                .hint_text("preset name"),
        );
        let name_ok = !preset_name_draft.trim().is_empty();
        if ui
            .add_enabled(name_ok, egui::Button::new("save"))
            .on_hover_text("save the current values under this name")
            .clicked()
        {
            *outcome = SettingsOutcome::SavePreset(preset_name_draft.trim().to_owned());
        }
    });
    for name in names {
        if crate::widgets::asked_delete(ui, asking.with(name), name) {
            *outcome = SettingsOutcome::DeletePreset(name.clone());
        }
    }
}

/// One input's widget, its label painted by the caller. The value enum always
/// matches its spec variant (both come from the same declaration); a mismatch
/// says so rather than panicking a frame. Returns whether the value changed this frame —
/// the signal the caller turns into a live preview. Free text is the one
/// widget that never reports a change: its intermediate states ("E", "EM")
/// are not values anyone asked to run. `applied` is the last committed
/// value: double-clicking a slider snaps back to it — the per-parameter
/// undo a live preview owes the hand that slipped. Widget ids use the full
/// title, which is the stable name. With `Always` for `clamping` a slider moves
/// a value that is not on its step as soon as it paints; with `Edits` a hand does.
pub(crate) fn input_row(
    ui: &mut egui::Ui,
    spec: &InputSpec,
    value: &mut InputValue,
    applied: &InputValue,
    clamping: egui::SliderClamping,
) -> bool {
    let palette = theme::get(ui.ctx());
    match (spec, value) {
        (InputSpec::Int { title, .. }, InputValue::Int(current)) => {
            let applied = match applied {
                InputValue::Int(applied) => Some(*applied),
                _ => None,
            };
            numeric_row(ui, spec, ("input-int", title), current, applied, clamping)
        }
        (InputSpec::Float { title, .. }, InputValue::Float(current)) => {
            let applied = match applied {
                InputValue::Float(applied) => Some(*applied),
                _ => None,
            };
            numeric_row(ui, spec, ("input-float", title), current, applied, clamping)
        }
        (InputSpec::Bool { .. }, InputValue::Bool(current)) => ui.checkbox(current, "").changed(),
        (InputSpec::Color { .. }, InputValue::Color(current)) => {
            let mut rgba = [current.r, current.g, current.b, current.a];
            if ui.color_edit_button_srgba_unmultiplied(&mut rgba).changed() {
                *current = Rgba8::new(rgba[0], rgba[1], rgba[2], rgba[3]);
                true
            } else {
                false
            }
        }
        (InputSpec::Str { title, options, .. }, InputValue::Str(current)) => {
            if options.is_empty() {
                ui.text_edit_singleline(current);
                false
            } else {
                let mut changed = false;
                egui::ComboBox::from_id_salt(("input-str", title))
                    .selected_text(current.clone())
                    .show_ui(ui, |ui| {
                        for option in options {
                            changed |= ui
                                .selectable_value(current, option.clone(), option)
                                .changed();
                        }
                    });
                changed
            }
        }
        (InputSpec::Time { .. }, InputValue::Str(current)) => {
            let mut minutes = parse_time_of_day(current).unwrap_or_default();
            // The field takes only what reads as a time, so "9:30" becomes 09:30.
            let field = egui::DragValue::new(&mut minutes)
                .range(0..=24 * 60 - 1)
                .custom_formatter(|minutes, _| fmt_time_of_day(minutes as u16))
                .custom_parser(|typed| parse_time_of_day(typed).map(f64::from));
            let changed = ui.add(field).changed();
            if changed {
                *current = fmt_time_of_day(minutes);
            }
            changed
        }
        (InputSpec::Source { title, .. }, InputValue::Source(current)) => {
            let mut changed = false;
            egui::ComboBox::from_id_salt(("input-source", title))
                .selected_text(current.as_str())
                .show_ui(ui, |ui| {
                    for source in SourceId::ALL {
                        changed |= ui
                            .selectable_value(current, source, source.as_str())
                            .changed();
                    }
                });
            changed
        }
        // Spec/value variant mismatch: impossible through the worker's
        // plumbing; drawing nothing beats panicking the frame.
        _ => {
            ui.label(egui::RichText::new("(unrenderable input)").color(palette.text_muted()));
            false
        }
    }
}

#[cfg(test)]
mod tests;
