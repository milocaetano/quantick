//! The replay page's card for its market: saved-day count, month calendar,
//! the picked day with Play and Download, and the footer's choices on how a
//! recording opens.

use std::path::PathBuf;

use eframe::egui;
use egui_phosphor::regular as icons;
use quantick_appearance::Token;
use quantick_appearance::panel_chrome::{self as chrome, BAND_STATE_SIZE, BLOCK_PAD_PX};
use quantick_engine::civil::{CivilDate, parse_iso_date, weekday_abbr};
use quantick_feed::replay_desk::GetDataPanel;
use quantick_paper::report::calendar::month_name;
use quantick_replay::recording::{book_path, is_recording};
use quantick_replay::{Library, clock::SPEEDS};
use quantick_ui_model::replay_browser::Intent;

use super::BrowserPaint;
use super::page::muted;
use crate::panel_chrome::{block, block_head, panel_foot};
use crate::theme;

const GAP: f32 = 4.0;
const CELL_HEIGHT: f32 = 26.0;
const BUTTON_HEIGHT: f32 = 30.0;
const FOOT_LABEL: f32 = 84.0;

/// What the folder holds of the picked day.
struct PickedTape {
    path: PathBuf,
    size: String,
    detail: String,
    /// A recording, and whether its book is there.
    recorded: Option<bool>,
    /// A downloaded file of the day is there too, or alone.
    downloaded: bool,
    /// A recording of the day stands beside the file Play opens.
    recorded_too: bool,
}

impl BrowserPaint<'_, '_> {
    /// The chosen market's card.
    pub(super) fn draw_card(&mut self, ui: &mut egui::Ui) {
        if self.view.io.get_data.symbol.trim().is_empty() {
            return;
        }
        block(ui, |ui| {
            let panel = &self.view.io.get_data;
            let symbol = panel.symbol.trim().to_owned();
            let mut markets = self.view.sources.markets.iter();
            let listed =
                markets.find(|market| market.feed_id == panel.provider && market.symbol == symbol);
            let asset = listed
                .map(|market| market.asset.clone())
                .filter(|asset| *asset != symbol);
            let saved = match panel.days.held.tapes().len() {
                0 => "nothing saved yet".to_owned(),
                1 => "1 day saved".to_owned(),
                days => format!("{days} days saved"),
            };
            block_head(ui, |ui| {
                let palette = theme::get(ui.ctx());
                ui.horizontal(|ui| {
                    ui.label(egui::RichText::new(symbol).monospace());
                    if let Some(asset) = asset {
                        ui.label(egui::RichText::new(asset).small());
                    }
                    let right = egui::Layout::right_to_left(egui::Align::Center);
                    ui.with_layout(right, |ui| {
                        let ink = *palette.get(chrome::BAND_STATE.ink);
                        let words = egui::RichText::new(saved).size(BAND_STATE_SIZE);
                        ui.label(words.color(ink));
                    });
                });
            });
            egui::Frame::NONE.inner_margin(BLOCK_PAD_PX).show(ui, |ui| {
                ui.set_min_width(ui.available_width());
                self.draw_calendar(ui);
                // No day to pick is no date line and no buttons.
                let loading = self.session.state().loading.is_some();
                if loading || self.view.io.get_data.has_days() {
                    self.draw_actions(ui);
                }
            });
        });
    }

    /// The picked day's tape, when the folder holds it.
    fn picked_tape(&self) -> Option<PickedTape> {
        let panel = &self.view.io.get_data;
        let library = self.session.state().library.as_ref()?;
        let day = panel.days.selection.only()?;
        let entry = library.day(&panel.provider, panel.symbol.trim(), day)?;
        // A download never writes over a recording, so only a downloaded file
        // of this day is downloaded again.
        let date = entry.date;
        let of_day = |recording: bool| {
            library.sessions.iter().any(|held| {
                held.symbol == entry.symbol
                    && held.date == date
                    && held.is_of(&panel.provider)
                    && is_recording(&held.path) == recording
            })
        };
        let downloaded = of_day(false);
        let recorded = is_recording(&entry.path);
        let recorded_too = !recorded && of_day(true);
        Some(PickedTape {
            path: entry.path.clone(),
            size: entry.size_label(),
            detail: entry.detail_line(),
            recorded: recorded.then(|| book_path(&entry.path).is_file()),
            downloaded,
            recorded_too,
        })
    }

    fn draw_actions(&mut self, ui: &mut egui::Ui) {
        let palette = theme::get(ui.ctx());
        if let Some(loading) = &self.session.state().loading {
            ui.horizontal(|ui| crate::loading::inline(ui, &format!("loading {loading}")));
            return;
        }
        let tape = self.picked_tape();
        let blocked = if self.unserved() {
            Some("No download")
        } else {
            self.view.io.get_data.download_block()
        };
        let panel = &self.view.io.get_data;
        let day = panel.days.selection.only();
        let one = day.is_some();
        let title = day.and_then(day_title);
        let (line, detail) = match &tape {
            Some(tape) => {
                let kind = match tape.recorded {
                    Some(true) => "Recorded with book",
                    Some(false) => "Recorded",
                    None => "Saved",
                };
                let mut line = format!("{kind}, {}. Opens at once.", tape.size);
                if tape.recorded_too {
                    line.push_str(" A recording is listed too.");
                }
                (line, Some(&tape.detail))
            }
            None if !one => (String::new(), None),
            None if blocked.is_some() => ("Not saved yet.".to_owned(), None),
            None => ("Not saved yet. Play downloads it first.".to_owned(), None),
        };
        let estimate = (tape.is_none()).then(|| panel.estimate_line()).flatten();
        ui.separator();
        // The lines are always there, so a pick never moves Play.
        ui.label(egui::RichText::new(title.as_deref().unwrap_or(" ")).strong());
        let words = ui.label(egui::RichText::new(line).small());
        if let Some(detail) = detail {
            words.on_hover_text(detail);
        }
        muted(ui, estimate.as_deref().unwrap_or(" "));
        let paused = self.session.state().opens_paused;
        let (mut play, mut download) = (false, false);
        ui.horizontal(|ui| {
            let width = (ui.available_width() - ui.spacing().item_spacing.x) / 2.0;
            let size = egui::vec2(width, BUTTON_HEIGHT);
            let words = if paused { "Open paused" } else { "Play" };
            let label = egui::RichText::new(format!("{} {words}", icons::PLAY))
                .color(*palette.get(Token::PanelPlateInk));
            let button = egui::Button::new(label)
                .fill(*palette.get(Token::PanelPlate))
                .min_size(size);
            play = ui
                .add_enabled(tape.is_some() || (one && blocked.is_none()), button)
                .on_disabled_hover_text(blocked.unwrap_or("Pick one day"))
                .clicked();
            let again = tape.as_ref().is_some_and(|tape| tape.downloaded);
            let words = if again { "Download again" } else { "Download" };
            let button = egui::Button::new(words).min_size(size);
            let mut button = ui.add_enabled(blocked.is_none(), button);
            if again {
                button = button.on_hover_text("Replaces the saved file");
            }
            download = button
                .on_disabled_hover_text(blocked.unwrap_or_default())
                .clicked();
        });
        if let Some(error) = &self.session.state().error {
            ui.colored_label(palette.warn(), error);
        }
        let folder = self.session.state().folder.clone();
        match tape {
            Some(tape) if play => self.dispatch(Intent::Play(tape.path)),
            _ if play => {
                self.view.io.get_data.download_and_play(&folder);
                self.dispatch(Intent::WantPlay(paused));
            }
            _ if download => self.view.io.get_data.download(&folder),
            _ => {}
        }
    }

    /// The page's footer. It is laid out from the foot up: last row first.
    pub(super) fn draw_foot(&mut self, ui: &mut egui::Ui) {
        let (speed, paused) = {
            let state = self.session.state();
            (state.speed, state.opens_paused)
        };
        let (mut faster, mut opens) = (None, None);
        panel_foot(ui, |ui| {
            let speeds = SPEEDS.map(|one| {
                let words = if one.fract() == 0.0 {
                    format!("{one:.0}×")
                } else {
                    format!("{one}×")
                };
                (words, (speed - one).abs() < f32::EPSILON)
            });
            faster = segments(ui, "Replay speed", &speeds).map(|at| SPEEDS[at]);
            let choices = [
                ("Playing".to_owned(), !paused),
                ("Paused".to_owned(), paused),
            ];
            opens = segments(ui, "Replay opens", &choices).map(|at| at == 1);
        });
        if let Some(speed) = faster {
            self.dispatch(Intent::SetSpeed(speed));
        }
        if let Some(paused) = opens {
            self.dispatch(Intent::SetOpensPaused(paused));
        }
    }
}

/// A named row of joined buttons of one width; the pressed one's place.
fn segments(ui: &mut egui::Ui, name: &str, choices: &[(String, bool)]) -> Option<usize> {
    let palette = theme::get(ui.ctx());
    let mut pressed = None;
    ui.horizontal(|ui| {
        let height = ui.spacing().interact_size.y + GAP;
        ui.allocate_ui_with_layout(
            egui::vec2(FOOT_LABEL, height),
            egui::Layout::left_to_right(egui::Align::Center),
            |ui| {
                ui.set_min_width(FOOT_LABEL);
                ui.label(egui::RichText::new(name).small());
            },
        );
        ui.spacing_mut().item_spacing.x = 0.0;
        ui.spacing_mut().button_padding.x = 0.0;
        let width = ui.available_width() / choices.len() as f32;
        for (at, (words, selected)) in choices.iter().enumerate() {
            let (fill, ink) = if *selected {
                (Token::PanelPlate, Token::PanelPlateInk)
            } else {
                (Token::PanelBlock, Token::PanelStrongInk)
            };
            let words = egui::RichText::new(words).small().color(*palette.get(ink));
            let button = egui::Button::new(words)
                .fill(*palette.get(fill))
                .stroke(egui::Stroke::new(1.0, *palette.get(chrome::BLOCK_EDGE)))
                .corner_radius(0.0)
                .min_size(egui::vec2(width, height));
            if ui.add(button).clicked() {
                pressed = Some(at);
            }
        }
    });
    pressed
}

/// `Wed 16 Dec 2026`.
pub(super) fn day_title(iso: &str) -> Option<String> {
    let date = parse_iso_date(iso)?;
    let (year, month, day) = date.ymd();
    let weekday = weekday_abbr(date.weekday());
    let month = month_name(month).get(..3)?;
    Some(format!("{weekday} {day:02} {month} {year}"))
}

/// One month of the offered days, the saved ones dotted; a click picks.
pub(super) fn month_grid(
    ui: &mut egui::Ui,
    panel: &mut GetDataPanel,
    source: &str,
    library: Option<&Library>,
) {
    let palette = theme::get(ui.ctx());
    let shown = panel.month;
    ui.horizontal(|ui| {
        if ui.button(icons::CARET_LEFT).clicked() {
            panel.month = shown.offset_months(-1);
        }
        let right = egui::Layout::right_to_left(egui::Align::Center);
        ui.with_layout(right, |ui| {
            if ui.button(icons::CARET_RIGHT).clicked() {
                panel.month = shown.offset_months(1);
            }
            let (year, month, _) = shown.ymd();
            let words = format!("{} {year}", month_name(month));
            let centred = egui::Layout::centered_and_justified(egui::Direction::LeftToRight);
            ui.with_layout(centred, |ui| ui.label(words));
        });
    });
    let width = ((ui.available_width() - 6.0 * GAP) / 7.0).floor();
    let cell = egui::vec2(width, CELL_HEIGHT);
    egui::Grid::new("replay_calendar")
        .num_columns(7)
        .min_col_width(width)
        .spacing([GAP, GAP])
        .show(ui, |ui| {
            for name in ["Mo", "Tu", "We", "Th", "Fr", "Sa", "Su"] {
                ui.vertical_centered(|ui| muted(ui, name));
            }
            ui.end_row();
            let first = panel.month;
            for _ in 0..first.weekday() {
                ui.label("");
            }
            let end = first.offset_months(1).day_number();
            for date in (first.day_number()..end).map(CivilDate::from_day_number) {
                let iso = date.iso();
                let number = format!("{:>2}", date.ymd().2);
                let text = egui::RichText::new(number).monospace();
                if !panel.offers(&iso) {
                    // A button like its neighbours, so the columns line up.
                    let off = egui::Button::new(text.color(palette.text_muted()))
                        .frame(false)
                        .min_size(cell);
                    ui.add_enabled(false, off);
                } else {
                    let saved = panel.days.held.contains(&iso);
                    let tape = library
                        .filter(|_| saved)
                        .and_then(|held| held.day(&panel.provider, panel.symbol.trim(), &iso));
                    let holed = tape.is_some_and(|entry| entry.holed);
                    let picked = panel.days.selection.contains(&iso);
                    let (fill, ink) = if picked {
                        (palette.accent(), *palette.get(Token::PanelPlateInk))
                    } else if holed {
                        (*palette.get(Token::PanelBlock), palette.warn())
                    } else {
                        (*palette.get(Token::PanelBlock), palette.text_primary())
                    };
                    let button = egui::Button::new(text.color(ink))
                        .fill(fill)
                        .stroke(egui::Stroke::new(1.0, *palette.get(chrome::BLOCK_EDGE)))
                        .min_size(cell);
                    let button = ui.add(button);
                    if saved {
                        let dot = match (picked, holed) {
                            (true, _) => ink,
                            (_, true) => palette.warn(),
                            _ => *palette.get(Token::PanelGainInk),
                        };
                        let at = button.rect.center_bottom() - egui::vec2(0.0, 4.0);
                        ui.painter().circle_filled(at, 2.0, dot);
                    }
                    let hover = match (holed, saved) {
                        (true, _) => "saved, with holes",
                        (_, true) => "saved",
                        _ => source,
                    };
                    if button.on_hover_text(format!("{iso} · {hover}")).clicked() {
                        let keys = ui.input(|i| i.modifiers);
                        let days = panel.shown_days();
                        (panel.days.selection).press(&iso, &days, keys.command, keys.shift);
                    }
                }
                if date.weekday() == 6 {
                    ui.end_row();
                }
            }
        });
    ui.horizontal(|ui| {
        let saved = *palette.get(Token::PanelGainInk);
        legend(ui, "saved", saved, egui::Stroke::NONE, 3.0);
        legend(ui, "picked", palette.accent(), egui::Stroke::NONE, 5.0);
        let edge = egui::Stroke::new(1.0, *palette.get(chrome::BLOCK_EDGE));
        legend(ui, "not saved", egui::Color32::TRANSPARENT, edge, 5.0);
    });
}

/// One mark of the legend, round for a small `half` and square for a large one.
fn legend(ui: &mut egui::Ui, name: &str, fill: egui::Color32, edge: egui::Stroke, half: f32) {
    let (rect, _) = ui.allocate_exact_size(egui::vec2(10.0, 10.0), egui::Sense::hover());
    let mark = egui::Rect::from_center_size(rect.center(), egui::Vec2::splat(2.0 * half));
    let round = if half < 4.0 { half } else { 2.0 };
    let painter = ui.painter();
    painter.rect(mark, round, fill, edge, egui::StrokeKind::Inside);
    muted(ui, name);
}
