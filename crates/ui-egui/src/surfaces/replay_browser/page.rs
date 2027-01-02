//! The drawer's replay page: a market, its days, Play and Download.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use eframe::egui;
use egui_phosphor::regular as icons;
use quantick_feed::plugin::replay_provider;
use quantick_feed::replay_desk::{CONTEXT_CHOICES, DayBeforeStage, Phase};
use quantick_replay::download_selection::{DayStatus, prints};
use quantick_replay::{SessionEntry, format};
use quantick_ui_model::replay_browser::{Intent, LookUpFacts};

use super::{BrowserPaint, calendar};
use crate::theme::{self, supporting_label};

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
        self.ask_if_due();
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
                        self.draw_whose(ui);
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
    pub(super) fn choose_market(&mut self, provider: &str, symbol: &str) {
        let library = self.session.state().library.as_ref();
        let panel = &mut self.view.io.get_data;
        if (panel.provider.as_str(), panel.symbol.as_str()) != (provider, symbol) {
            (self.view.all_assets, self.view.every_row) = (false, false);
        }
        panel.choose(provider, symbol, library);
    }

    pub(super) fn look_up(&mut self) {
        let folder = self.session.state().folder.clone();
        let panel = &mut self.view.io.get_data;
        if panel.probe_keeping(&folder) {
            self.view.auto.asked(&panel.provider, panel.symbol.trim());
        }
    }

    /// Ask the chosen market's days without being told to, when that is due.
    fn ask_if_due(&mut self) {
        let panel = &self.view.io.get_data;
        let provider = panel.provider.as_str();
        // A source nothing configures is not among the venues.
        let mut venues = self.view.sources.venues.iter();
        let folder = !self.session.state().folder.trim().is_empty();
        let served = !self.unserved() && venues.any(|venue| venue.feed_id == provider);
        let facts = LookUpFacts {
            provider,
            symbol: panel.symbol.trim(),
            may_ask: served
                && folder
                && !self.view.background
                && self.view.picker.is_none()
                && !panel.is_busy()
                && !matches!(panel.phase, Phase::Failed { .. }),
            asking: matches!(panel.phase, Phase::Probing),
            answered: panel.looked_up(),
        };
        if self.view.auto.step(facts) {
            self.look_up();
        }
    }

    /// `provider` as the market list names it: its feed's name where several
    /// providers share a plugin's.
    pub(super) fn source_name(&self, provider: &str) -> String {
        let venue = self.view.sources.venues.iter();
        let venue = venue.map(|venue| (&venue.feed_id, &venue.name));
        let named = venue.into_iter().find(|(id, _)| *id == provider);
        named.map_or_else(|| replay_provider(provider).1, |(_, name)| name.clone())
    }

    /// Whose asset the field holds: the chart's, or another.
    fn draw_whose(&mut self, ui: &mut egui::Ui) {
        let state = self.session.state();
        let Some((provider, symbol)) = state.chart_market() else {
            return;
        };
        let panel = &self.view.io.get_data;
        if (panel.provider.as_str(), panel.symbol.as_str()) == (provider, symbol) {
            muted(ui, "From the chart on screen. Type to change it.");
            return;
        }
        let (provider, symbol) = (provider.to_owned(), symbol.to_owned());
        let mut back = false;
        ui.horizontal_wrapped(|ui| {
            muted(ui, "Not the asset on the chart.");
            back = ui.link(format!("Use {symbol}")).clicked();
        });
        if back {
            self.choose_market(&provider, &symbol);
        }
    }

    /// Whether the chosen market's provider downloads no days, or its plugin
    /// is missing.
    pub(super) fn unserved(&self) -> bool {
        let provider = &self.view.io.get_data.provider;
        let mut venues = self.view.sources.venues.iter();
        !replay_provider(provider).0
            || venues.any(|venue| venue.feed_id == *provider && venue.missing.is_some())
    }

    pub(super) fn draw_calendar(&mut self, ui: &mut egui::Ui) {
        let (mut look_up, mut cancel) = (false, false);
        let unserved = self.unserved();
        let problem = self.session.state().folder_problem();
        let source = self.source_name(&self.view.io.get_data.provider);
        let panel = &mut self.view.io.get_data;
        let days = panel.has_days();
        let library = self.session.state().library.as_ref();
        // Nothing to pick from is no calendar, rather than an empty month.
        if days {
            calendar::month_grid(ui, panel, &source, library);
        }
        let symbol = panel.symbol.trim();
        let asking = !unserved && matches!(panel.phase, Phase::Probing);
        // One line of one height, whatever it says: Play stays put.
        ui.horizontal_wrapped(|ui| {
            ui.set_min_height(ui.spacing().interact_size.y);
            if unserved {
                muted(ui, &format!("No download for {symbol}."));
            } else if asking {
                let words = format!("Asking {source} which days it has");
                crate::loading::inline(ui, &words);
                cancel = ui.button("Cancel").clicked();
                return;
            }
            if !unserved && !symbol.is_empty() && !panel.looked_up() && !panel.is_busy() {
                look_up = ui.button("Ask now").clicked();
            }
            if !days && !symbol.is_empty() && !panel.is_busy() {
                match problem {
                    // Nothing is said of days before they were asked for.
                    Some(why) if panel.looked_up() || unserved => {
                        muted(ui, &format!("No days: {why}."));
                    }
                    Some(_) => {}
                    None if panel.looked_up() => muted(ui, "No days."),
                    None => {}
                }
            }
        });
        if asking && !days {
            muted(
                ui,
                &format!(
                    "No day of {symbol} is on this computer. The calendar appears \
                     here with the days you can play or download."
                ),
            );
        }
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
        // Whatever the card shows: a file that failed to open says why.
        if let Some(error) = &self.session.state().error {
            ui.colored_label(palette.warn(), error);
        }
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
        egui::CollapsingHeader::new(more_title(ui))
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

    /// Recordings neither the calendar nor the saved days reach: no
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

/// "More options", saying beside it what is under it.
fn more_title(ui: &egui::Ui) -> egui::text::LayoutJob {
    let ink = theme::get(ui.ctx()).text_muted();
    let mut title = egui::text::LayoutJob::default();
    let style = ui.style();
    let main = egui::RichText::new("More options");
    let under = egui::RichText::new("   earlier days, folder, files");
    for words in [main, under.small().color(ink)] {
        words.append_to(
            &mut title,
            style,
            egui::FontSelection::Default,
            egui::Align::Center,
        );
    }
    title
}

/// An undated recording's row.
fn row(entry: &SessionEntry) -> String {
    format!("{}      {}", entry.label(), entry.size_label())
}

pub(super) fn muted(ui: &mut egui::Ui, text: &str) {
    let ink = theme::get(ui.ctx()).text_muted();
    ui.label(egui::RichText::new(text).color(ink).small());
}
