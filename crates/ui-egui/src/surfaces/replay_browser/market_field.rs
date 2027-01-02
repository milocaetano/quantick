//! The replay page's market field: an autocomplete over the New palette's own
//! list and row painter, whose pick is a market and its source together.

use eframe::egui::{self, Key, Modifiers};
use quantick_feed::plugin::replay_provider;
use quantick_ui_model::replay_browser::market_list;
use quantick_workspace::market_list::{MarketListing, MarketPalette};

use super::BrowserPaint;
use crate::surfaces::market_palette::paint_row;
use crate::theme;

const LIST_WIDTH_PX: f32 = 420.0;
const LIST_MAX_PX: f32 = 380.0;
/// The list answers the arrows; egui must not move focus on them.
const LOCKED: egui::EventFilter = egui::EventFilter {
    tab: false,
    horizontal_arrows: true,
    vertical_arrows: true,
    escape: false,
};

impl BrowserPaint<'_, '_> {
    pub(super) fn draw_market(&mut self, ui: &mut egui::Ui) {
        let id = ui.make_persistent_id("replay_market");
        // Taken before the field, which would move its cursor with them.
        let mut moves = Vec::new();
        if self.view.picker.is_some() && ui.memory(|memory| memory.has_focus(id)) {
            ui.input_mut(|input| {
                for (key, delta) in [(Key::ArrowUp, -1), (Key::ArrowDown, 1)] {
                    if input.consume_key(Modifiers::NONE, key) {
                        moves.push(delta);
                    }
                }
            });
        }
        let market = self.view.io.get_data.symbol.clone();
        let mut text = match &self.view.picker {
            Some(picker) => picker.query().to_owned(),
            None => market.clone(),
        };
        let hint = if market.is_empty() { "Market" } else { &market };
        let field = egui::TextEdit::singleline(&mut text)
            .id(id)
            .hint_text(hint)
            .desired_width(f32::INFINITY);
        let field = ui.add(field);
        ui.memory_mut(|memory| memory.set_focus_lock_filter(id, LOCKED));
        // It opens empty, as the New palette does. A click reopens it on a
        // field that kept the keyboard while the window was away.
        let opens = field.gained_focus() || field.clicked();
        if opens && self.view.picker.is_none() {
            self.view.picker = Some(MarketPalette::default());
        } else if field.changed() {
            let picker = self.view.picker.get_or_insert_default();
            picker.set_query(&text);
        }
        let Some(picker) = self.view.picker.as_mut() else {
            return;
        };
        let named = |provider: &str| replay_provider(provider).1;
        let (state, sources) = (self.session.state(), &self.view.sources);
        let listing = market_list(state, sources, named, picker.query());
        for &delta in &moves {
            picker.move_selection(delta, &listing);
        }
        let entered = field.lost_focus() && ui.input(|input| input.key_pressed(Key::Enter));
        let mut picked = entered.then(|| {
            let row = picker.selected_row(&listing);
            let row = row.map(|row| (row.feed_id.clone(), row.symbol.clone()));
            // No row: one source alone is asked for what was typed.
            let typed = picker.query().trim();
            row.or_else(|| match sources.venues.as_slice() {
                [only] if !typed.is_empty() => Some((only.feed_id.clone(), typed.to_owned())),
                _ => None,
            })
        });
        let (mut over, mut clicked) = (false, None);
        if !listing.groups.is_empty() {
            let follow = !moves.is_empty();
            (over, clicked) = draw_list(ui, &field, picker, &listing, follow);
        }
        if clicked.is_some() {
            picked = Some(clicked);
        }
        let escaped = ui.input(|input| input.key_pressed(Key::Escape));
        if picked.is_some() || escaped || !(field.has_focus() || over) {
            self.view.picker = None;
        }
        let Some((provider, symbol)) = picked.flatten() else {
            return;
        };
        ui.memory_mut(|memory| memory.surrender_focus(id));
        // A file that names no source stays with the one shown, which is not
        // asked for days it does not know.
        let listed = !provider.is_empty();
        let shown = self.view.io.get_data.provider.clone();
        self.choose_market(if listed { &provider } else { &shown }, &symbol);
        if listed && !self.unserved() {
            self.look_up();
        }
    }
}

/// The list under the field, over the page: whether the pointer is on it, and
/// the `(provider, symbol)` clicked.
fn draw_list(
    ui: &egui::Ui,
    field: &egui::Response,
    picker: &mut MarketPalette,
    listing: &MarketListing,
    follow: bool,
) -> (bool, Option<(String, String)>) {
    let colors = theme::get(ui.ctx());
    let moved = ui.input(|input| input.pointer.delta() != egui::Vec2::ZERO);
    let mut clicked = None;
    let area = egui::Area::new(field.id.with("list"))
        .order(egui::Order::Foreground)
        .fixed_pos(field.rect.left_bottom())
        .constrain(true);
    let shown = area.show(ui.ctx(), |ui| {
        let frame = egui::Frame::popup(ui.style()).fill(colors.chrome());
        frame.show(ui, |ui| {
            ui.set_width(LIST_WIDTH_PX.max(field.rect.width()));
            // Else an area keeps the height of its first, shorter list.
            let scroll = egui::ScrollArea::vertical().max_height(LIST_MAX_PX);
            let scroll = scroll.min_scrolled_height(LIST_MAX_PX);
            scroll.auto_shrink([false, true]).show(ui, |ui| {
                for group in &listing.groups {
                    let heading = egui::RichText::new(group.heading.to_uppercase()).small();
                    ui.label(heading.color(colors.text_faint()));
                    for row in &group.rows {
                        let selected = picker.is_selected(listing, row);
                        let response = paint_row(ui, row, selected);
                        if follow && selected {
                            response.scroll_to_me(None);
                        }
                        if response.hovered() && moved {
                            picker.select(listing, row);
                        }
                        if response.clicked() {
                            clicked = Some((row.feed_id.clone(), row.symbol.clone()));
                        }
                    }
                }
            });
        });
    });
    let pointer = ui.input(|input| input.pointer.latest_pos());
    let over = pointer.is_some_and(|at| shown.response.rect.contains(at));
    (over, clicked)
}
