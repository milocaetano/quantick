//! The drawer's replay page: a market, its days, Play and Download.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use eframe::egui;
use egui_phosphor::regular as icons;
use quantick_engine::civil::parse_iso_date;
use quantick_feed::plugin::replay_provider;
use quantick_feed::replay_desk::{CONTEXT_CHOICES, DayBeforeStage, Phase};
use quantick_replay::download_selection::{DayStatus, prints};
use quantick_replay::{SessionEntry, format};
use quantick_ui_model::replay_browser::Intent;

use super::{BrowserPaint, calendar};
use crate::theme::{self, supporting_label};

/// The Downloaded list's rows on screen; the rest scroll.
const SAVED_ROWS: f32 = 6.0;

impl BrowserPaint<'_, '_> {
    /// The drawer's replay page.
    pub(crate) fn draw_page(&mut self, ui: &mut egui::Ui) {
        let state = self.session.state();
        if state.library.is_none() && !state.folder.trim().is_empty() {
            self.dispatch(Intent::Rescan);
        }
        if !self.view.seeded
            && let Some((provider, symbol)) = (self.session.state().chart_market())
                .map(|(provider, symbol)| (provider.to_owned(), symbol.to_owned()))
        {
            self.view.seeded = true;
            if self.view.io.get_data.symbol.is_empty() {
                self.choose_market(&provider, &symbol);
            }
        }
        // The footer stands at the dock's foot; the rest scrolls above it.
        ui.with_layout(egui::Layout::bottom_up(egui::Align::Min), |ui| {
            self.draw_foot(ui);
            ui.with_layout(egui::Layout::top_down(egui::Align::Min), |ui| {
                egui::ScrollArea::vertical()
                    .id_salt("replay_page")
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        ui.spacing_mut().item_spacing.y = 6.0;
                        self.draw_market(ui);
                        self.draw_card(ui);
                        // Below the buttons, so that progress never moves them.
                        self.draw_status(ui);
                        self.draw_saved(ui);
                        self.draw_more(ui);
                    });
            });
        });
    }

    /// `provider`'s `symbol` becomes the page's market, opened on its latest
    /// saved month.
    fn choose_market(&mut self, provider: &str, symbol: &str) {
        let library = self.session.state().library.as_ref();
        self.view.io.get_data.choose(provider, symbol, library);
    }

    fn look_up(&mut self) {
        let folder = self.session.state().folder.clone();
        self.view.io.get_data.probe(&folder);
    }

    /// Whether the chosen market's provider downloads no days.
    pub(super) fn unserved(&self) -> bool {
        !replay_provider(&self.view.io.get_data.provider).0
    }

    fn draw_market(&mut self, ui: &mut egui::Ui) {
        let mut typed = self.view.io.get_data.symbol.clone();
        let shown = self.view.io.get_data.provider.clone();
        let field = egui::TextEdit::singleline(&mut typed)
            .hint_text("Market")
            .desired_width(f32::INFINITY);
        let response = ui.add(field);
        if response.changed() {
            self.choose_market(&shown, &typed);
        }
        let entered = response.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
        let mut picked = entered.then(|| (shown.clone(), typed.trim().to_owned(), true));
        ui.horizontal_wrapped(|ui| {
            let markets = &self.session.state().offered_markets;
            let exact = markets.iter().any(|(_, symbol)| *symbol == typed);
            let wanted = if exact {
                String::new()
            } else {
                typed.to_uppercase()
            };
            let matching = markets.iter();
            for (provider, symbol) in
                matching.filter(|(_, symbol)| symbol.to_uppercase().contains(&wanted))
            {
                // A saved symbol no provider lists stays with the one shown,
                // which is not asked for days it does not know.
                let listed = !provider.is_empty();
                let whose = Some(provider).filter(|one| !one.is_empty());
                let whose = whose.unwrap_or(&shown);
                let name = replay_provider(whose).1;
                // Two providers' chips of one symbol are told apart by name.
                let twice = markets.iter().filter(|one| one.1 == *symbol).count() > 1;
                let label = if twice {
                    format!("{symbol} · {name}")
                } else {
                    symbol.clone()
                };
                let selected = typed == *symbol && shown == *whose;
                let chip =
                    egui::Button::selectable(selected, egui::RichText::new(label).monospace());
                if ui.add(chip).on_hover_text(name).clicked() {
                    picked = Some((whose.clone(), symbol.clone(), listed));
                }
            }
        });
        if let Some((provider, symbol, listed)) = picked.filter(|(_, symbol, _)| !symbol.is_empty())
        {
            self.choose_market(&provider, &symbol);
            if listed && !self.unserved() {
                self.look_up();
            }
        }
    }

    pub(super) fn draw_calendar(&mut self, ui: &mut egui::Ui) {
        let (mut look_up, mut cancel) = (false, false);
        let unserved = self.unserved();
        let problem = self.session.state().folder_problem();
        let panel = &mut self.view.io.get_data;
        let source = replay_provider(&panel.provider).1;
        let days = panel.has_days();
        let library = self.session.state().library.as_ref();
        // Nothing to pick from is no calendar, rather than an empty month.
        if days {
            calendar::month_grid(ui, panel, &source, library);
        }
        let symbol = panel.symbol.trim();
        // One line of one height, whatever it says: Play stays put.
        ui.horizontal(|ui| {
            ui.set_min_height(ui.spacing().interact_size.y);
            if unserved {
                muted(ui, &format!("No download for {symbol}."));
            } else if matches!(panel.phase, Phase::Probing) {
                crate::loading::inline(ui, &format!("asking {source}"));
                cancel = ui.button("Cancel").clicked();
                return;
            }
            if !symbol.is_empty() && !panel.looked_up() && !panel.is_busy() {
                look_up = ui.link(format!("Days from {source}")).clicked();
            }
            if !days && !symbol.is_empty() && !panel.is_busy() {
                match problem {
                    Some(why) => muted(ui, &format!("No days: {why}.")),
                    None if panel.looked_up() => muted(ui, "No days."),
                    None => {}
                }
            }
        });
        if cancel {
            panel.cancel();
        }
        if look_up {
            self.look_up();
        }
    }

    /// Progress, the source's question and what went wrong.
    fn draw_status(&mut self, ui: &mut egui::Ui) {
        let palette = theme::get(ui.ctx());
        let panel = &mut self.view.io.get_data;
        let mut cancel = false;
        // A download left running for another market says whose it is.
        let other = panel.other_market().map(str::to_owned);
        let quiet = matches!(panel.phase, Phase::Idle) && panel.day_before_stage.is_none();
        if let Some(market) = other.filter(|_| !quiet || panel.days.batch().is_some()) {
            muted(ui, &market);
        }
        match &panel.phase {
            Phase::Failed { headline, fix } => {
                ui.colored_label(palette.warn(), headline);
                if let Some(fix) = fix {
                    supporting_label(ui, fix);
                }
            }
            Phase::Running { ticks } if panel.days.batch().is_none() => {
                ui.horizontal(|ui| {
                    crate::loading::inline(ui, &panel.progress_line(*ticks));
                    cancel = ui.button("Cancel").clicked();
                });
            }
            Phase::Finished {
                ticks, complete, ..
            } => {
                let short = if *complete { "" } else { ", short run-up" };
                muted(
                    ui,
                    &format!("{} {} prints{short}", icons::CHECK, prints(*ticks)),
                );
            }
            _ => {}
        }
        match &panel.day_before_stage {
            Some(DayBeforeStage::Running { day, ticks }) => {
                ui.horizontal(|ui| {
                    let line = format!("{day}: {}", panel.progress_line(*ticks));
                    crate::loading::inline(ui, &line);
                    cancel |= ui.button("Cancel").clicked();
                });
            }
            Some(DayBeforeStage::Done { day, .. }) => muted(ui, &format!("{day} came too.")),
            Some(DayBeforeStage::Failed { day, headline }) => {
                ui.colored_label(palette.warn(), format!("No {day}: {headline}"));
            }
            None => {}
        }
        if let Some(batch) = panel.days.batch() {
            let asked = batch.template().context_sessions;
            for row in batch.rows() {
                let colour = match row.status {
                    DayStatus::Refused { .. } => palette.warn(),
                    _ => palette.text_muted(),
                };
                ui.label(egui::RichText::new(row.line(asked)).color(colour).small());
            }
            if batch.running().is_some() {
                // Rows already count prints; only bytes are news here.
                if panel.bytes_known() {
                    muted(ui, &panel.progress_line(0));
                }
                cancel |= ui.button("Cancel").clicked();
            } else {
                ui.label(batch.summary().line());
            }
        }
        if let Some(ask) = &panel.ask {
            muted(ui, &ask.label);
            ui.horizontal_wrapped(|ui| {
                for choice in &ask.choices {
                    let picked = panel.answer.as_ref() == Some(&choice.value);
                    if ui.selectable_label(picked, &choice.label).clicked() {
                        panel.answer = Some(choice.value.clone());
                    }
                }
            });
            supporting_label(ui, &ask.note);
        }
        if cancel {
            panel.cancel();
        }
    }

    fn draw_more(&mut self, ui: &mut egui::Ui) {
        let open = self.session.state().show_format.then_some(true);
        egui::CollapsingHeader::new("More")
            .id_salt("replay_more")
            .open(open)
            .show(ui, |ui| {
                self.draw_run_up(ui);
                self.draw_folder_row(ui);
                self.draw_other_files(ui);
                self.draw_problems(ui);
                self.draw_format_help(ui);
            });
    }

    fn draw_run_up(&mut self, ui: &mut egui::Ui) {
        let panel = &mut self.view.io.get_data;
        let busy = panel.is_busy();
        ui.horizontal_wrapped(|ui| {
            muted(ui, "Run-up, sessions");
            for choice in CONTEXT_CHOICES {
                let button =
                    egui::Button::selectable(panel.context_sessions == choice, choice.to_string());
                if ui.add_enabled(!busy, button).clicked() {
                    panel.context_sessions = choice;
                }
            }
        });
        let mut wanted = self.session.state().day_before;
        if ui.checkbox(&mut wanted, "The day before").changed() {
            self.dispatch(Intent::SetDayBefore(wanted));
        }
        let panel = &mut self.view.io.get_data;
        supporting_label(ui, panel.day_before_note());
    }

    pub(crate) fn draw_folder_row(&mut self, ui: &mut egui::Ui) {
        muted(ui, "Replay folder");
        let mut folder = self.session.state().folder.clone();
        let field = egui::TextEdit::singleline(&mut folder)
            .hint_text("…/replay")
            .desired_width(f32::INFINITY);
        let response = ui.add(field);
        if response.changed() {
            self.dispatch(Intent::SetFolderDraft(folder));
        }
        if response.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
            self.dispatch(Intent::ChooseFolder);
        }
        ui.horizontal(|ui| {
            if ui.button("Browse…").clicked() {
                self.dispatch(Intent::PickFolder);
            }
            if ui
                .button(icons::ARROW_CLOCKWISE)
                .on_hover_text("Scan again")
                .clicked()
            {
                self.dispatch(Intent::Rescan);
            }
        });
        if self.session.state().picker_pending {
            ui.horizontal(|ui| crate::loading::inline(ui, "waiting for the folder dialog"));
        }
    }

    /// Every saved day of the folder; a click readies its Play.
    fn draw_saved(&mut self, ui: &mut egui::Ui) {
        let state = self.session.state();
        if state.saved_days.is_empty() {
            return;
        }
        muted(ui, "Downloaded");
        let panel = &self.view.io.get_data;
        let mut picked = None;
        let row = ui.spacing().interact_size.y + ui.spacing().item_spacing.y;
        egui::ScrollArea::vertical()
            .id_salt("replay_saved")
            .max_height(SAVED_ROWS * row)
            .auto_shrink([false, true])
            .show(ui, |ui| {
                for saved in &state.saved_days {
                    let whose = Some(saved.provider.as_str()).filter(|one| !one.is_empty());
                    let whose = whose.unwrap_or(&panel.provider);
                    let shown = panel.provider == whose
                        && panel.symbol == saved.symbol
                        && panel.days.selection.only() == Some(saved.day.as_str());
                    let line = saved.line(&replay_provider(whose).1);
                    if ui.selectable_label(shown, line).clicked() {
                        picked = Some((whose.to_owned(), saved.symbol.clone(), saved.day.clone()));
                    }
                }
            });
        let Some((provider, symbol, day)) = picked else {
            return;
        };
        self.choose_market(&provider, &symbol);
        let panel = &mut self.view.io.get_data;
        if let Some(date) = parse_iso_date(&day) {
            panel.month = date.month_start();
        }
        let days = panel.shown_days();
        panel.days.selection.press(&day, &days, false, false);
    }

    /// Recordings neither the calendar nor the Downloaded list reaches: no
    /// date in the name, or a second file of one market and day.
    fn draw_other_files(&mut self, ui: &mut egui::Ui) {
        let state = self.session.state();
        let Some(library) = state.library.as_ref() else {
            return;
        };
        let listed: BTreeSet<&Path> = (state.saved_days.iter())
            .map(|saved| saved.path.as_path())
            .collect();
        let others: Vec<(PathBuf, String)> = (library.sessions.iter())
            .filter(|entry| !listed.contains(entry.path.as_path()))
            .map(|entry| {
                let mut label = row(entry);
                if entry.date.is_some() {
                    let file = entry.path.file_name().unwrap_or_default();
                    label = format!("{label} · {}", file.to_string_lossy());
                }
                (entry.path.clone(), label)
            })
            .collect();
        if others.is_empty() {
            return;
        }
        muted(ui, "Other files");
        for (path, label) in others {
            if ui.selectable_label(false, label).clicked() {
                self.dispatch(Intent::Play(path));
            }
        }
    }

    fn draw_problems(&mut self, ui: &mut egui::Ui) {
        let palette = theme::get(ui.ctx());
        let Some(library) = self.session.state().library.as_ref() else {
            return;
        };
        if library.problems.is_empty() {
            return;
        }
        let files = library.problems.iter().filter(|p| p.path.is_some()).count();
        let header = format!("{} file(s) were not loaded", files.max(1));
        egui::CollapsingHeader::new(egui::RichText::new(header).color(palette.warn()))
            .default_open(library.sessions.is_empty())
            .show(ui, |ui| {
                for problem in &library.problems {
                    ui.horizontal_wrapped(|ui| {
                        ui.monospace(problem.subject());
                        muted(ui, &problem.detail);
                    });
                    muted(ui, problem.advice());
                }
            });
    }

    pub(crate) fn draw_format_help(&mut self, ui: &mut egui::Ui) {
        let palette = theme::get(ui.ctx());
        let shown = self.session.state().show_format;
        let label = if shown {
            "Hide the file format"
        } else {
            "Show the file format"
        };
        let ink = if palette.resolved.dark {
            palette.text_muted()
        } else {
            palette.text_support()
        };
        if ui.link(egui::RichText::new(label).color(ink)).clicked() {
            self.dispatch(Intent::SetShowFormat(!shown));
        }
        if !self.session.state().show_format {
            return;
        }
        egui::Frame::NONE
            .fill(palette.replay_inset())
            .inner_margin(8.0)
            .corner_radius(4.0)
            .show(ui, |ui| {
                for paragraph in format::FORMAT_HELP.split("\n\n") {
                    let text = egui::RichText::new(paragraph)
                        .monospace()
                        .text_style(egui::TextStyle::Body)
                        .color(ink);
                    ui.add(egui::Label::new(text).selectable(true).wrap());
                    ui.add_space(6.0);
                }
            });
    }
}

/// An undated recording's row.
fn row(entry: &SessionEntry) -> String {
    format!("{}      {}", entry.label(), entry.size_label())
}

pub(super) fn muted(ui: &mut egui::Ui, text: &str) {
    let ink = theme::get(ui.ctx()).text_muted();
    ui.label(egui::RichText::new(text).color(ink).small());
}
