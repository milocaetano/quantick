//! The replay page's saved days: a click opens one.

use eframe::egui;
use quantick_appearance::Token;
use quantick_appearance::panel_chrome::{self as chrome, BLOCK_PAD_PX};
use quantick_engine::civil::parse_iso_date;
use quantick_feed::replay_desk::Phase;
use quantick_ui_model::replay_browser::{Intent, SavedDay, saved_list};

use super::BrowserPaint;
use super::calendar::day_title;
use super::page::muted;
use crate::theme;

/// Rows before "Show all" is pressed.
const FIRST_ROWS: usize = 5;
/// Rows on screen once every row is asked for; the rest scroll.
const SCROLLED_ROWS: f32 = 10.0;
const ROW_HEIGHT: f32 = 28.0;
const DATE_AT: f32 = 82.0;

impl BrowserPaint<'_, '_> {
    pub(super) fn draw_saved(&mut self, ui: &mut egui::Ui) {
        let state = self.session.state();
        if state.saved_days.is_empty() {
            return;
        }
        let panel = &self.view.io.get_data;
        let (provider, symbol) = (panel.provider.as_str(), panel.symbol.trim());
        let all = self.view.all_assets;
        let list = saved_list(&state.saved_days, provider, symbol, all);
        let heading = if list.of_asset {
            format!("Saved days of {symbol}: click to open")
        } else if list.own == 0 {
            "Saved days of other assets: click to open".to_owned()
        } else {
            "Saved days of all assets: click to open".to_owned()
        };
        let turn = match (list.of_asset, list.own) {
            (true, _) => Some("All assets".to_owned()),
            (false, 0) => None,
            _ => Some(format!("Only {symbol}")),
        };
        let mut turned = false;
        ui.horizontal_wrapped(|ui| {
            muted(ui, &heading);
            if let Some(turn) = turn {
                turned = ui.link(egui::RichText::new(turn).small()).clicked();
            }
        });
        let every = self.view.every_row;
        let count = if every {
            list.rows.len()
        } else {
            list.rows.len().min(FIRST_ROWS)
        };
        let (mut picked, mut more) = (None, false);
        let palette = theme::get(ui.ctx());
        egui::Frame::NONE
            .fill(*palette.get(Token::PanelBlock))
            .stroke(egui::Stroke::new(1.0, *palette.get(chrome::BLOCK_EDGE)))
            .corner_radius(4.0)
            .show(ui, |ui| {
                ui.set_min_width(ui.available_width());
                ui.spacing_mut().item_spacing.y = 0.0;
                egui::ScrollArea::vertical()
                    .id_salt("replay_saved")
                    .max_height(SCROLLED_ROWS * ROW_HEIGHT)
                    // The page scrolls too: without a floor a short dock
                    // squeezes the list to a line or two.
                    .min_scrolled_height((count as f32).min(SCROLLED_ROWS) * ROW_HEIGHT)
                    .auto_shrink([false, true])
                    // Only the rows on screen are worded.
                    .show_rows(ui, ROW_HEIGHT, count, |ui, shown| {
                        for saved in &list.rows[shown] {
                            let mut whose = saved.provider.as_str();
                            if whose.is_empty() {
                                whose = provider;
                            }
                            let source = self.source_name(whose);
                            let twice = (state.saved_days.iter()).any(|other| {
                                other.symbol == saved.symbol && other.provider != saved.provider
                            });
                            let named = twice.then_some(source.as_str());
                            let shown = provider == whose
                                && symbol == saved.symbol
                                && panel.days.selection.only() == Some(saved.day.as_str());
                            if saved_row(ui, saved, &source, named, shown) {
                                let (symbol, day) = (saved.symbol.clone(), saved.day.clone());
                                picked = Some((whose.to_owned(), symbol, day, saved.path.clone()));
                            }
                        }
                    });
                if !every && list.rows.len() > FIRST_ROWS {
                    let words = format!("Show all {} saved days", list.rows.len());
                    ui.vertical_centered(|ui| {
                        more = ui.link(words).clicked();
                    });
                    ui.add_space(4.0);
                }
            });
        if turned {
            (self.view.all_assets, self.view.every_row) = (!all, false);
        }
        self.view.every_row |= more;
        let Some((provider, symbol, day, path)) = picked else {
            return;
        };
        // A click opens the day, playing or paused as the footer says.
        self.choose_market(&provider, &symbol);
        let panel = &mut self.view.io.get_data;
        // Choosing the market again stops its question: nobody refused it.
        if !matches!(panel.phase, Phase::Probing) {
            self.view.auto.withdrawn();
        }
        if let Some(date) = parse_iso_date(&day) {
            panel.month = date.month_start();
        }
        let days = panel.shown_days();
        panel.days.selection.press(&day, &days, false, false);
        self.dispatch(Intent::Play(path));
    }
}

/// One day: its symbol, date, marks and size. Whether it was clicked.
fn saved_row(
    ui: &mut egui::Ui,
    saved: &SavedDay,
    source: &str,
    named: Option<&str>,
    shown: bool,
) -> bool {
    let palette = theme::get(ui.ctx());
    let size = egui::vec2(ui.available_width(), ROW_HEIGHT);
    let (rect, response) = ui.allocate_exact_size(size, egui::Sense::click());
    let line = saved.line(source);
    response.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, shown, &line));
    let painter = ui.painter_at(rect);
    if shown || response.hovered() {
        painter.rect_filled(rect, 0.0, ui.visuals().widgets.hovered.weak_bg_fill);
    }
    painter.hline(
        rect.x_range(),
        rect.bottom() - 0.5,
        egui::Stroke::new(1.0, *palette.get(chrome::BLOCK_EDGE)),
    );
    let small = egui::TextStyle::Small.resolve(ui.style());
    let body = egui::TextStyle::Body.resolve(ui.style());
    let mono = egui::TextStyle::Monospace.resolve(ui.style());
    let (ink, faint) = (palette.text_primary(), palette.text_muted());
    let left = rect.left_center() + egui::vec2(BLOCK_PAD_PX, 0.0);
    let right = rect.right_center() - egui::vec2(BLOCK_PAD_PX, 0.0);
    let middle = egui::Align2::LEFT_CENTER;
    let size_at = painter.text(
        right,
        egui::Align2::RIGHT_CENTER,
        &saved.size,
        small.clone(),
        faint,
    );
    // What follows the date stops short of the size.
    let rest = painter.with_clip_rect(rect.with_max_x(size_at.left() - GAP_PX));
    let name = rest.text(left, middle, &saved.symbol, mono, ink);
    // A long name pushes what follows.
    let date_x = DATE_AT.max(name.right() - left.x + GAP_PX);
    let date = day_title(&saved.day).unwrap_or_else(|| saved.day.clone());
    let mut marks: Vec<&str> = named.into_iter().collect();
    for mark in saved.marks() {
        marks.push(mark);
    }
    // Marks go under the date: beside it they are cut in a narrow dock.
    let lift = if marks.is_empty() { 0.0 } else { MARKS_LIFT };
    let date_at = left + egui::vec2(date_x, -lift);
    rest.text(date_at, middle, date, body, ink);
    let marks_at = left + egui::vec2(date_x, MARKS_LIFT + 2.0);
    rest.text(marks_at, middle, marks.join(" · "), small, faint);
    response.on_hover_text(line).clicked()
}

const GAP_PX: f32 = 6.0;
const MARKS_LIFT: f32 = 5.0;
