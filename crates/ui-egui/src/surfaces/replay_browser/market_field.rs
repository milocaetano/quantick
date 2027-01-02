//! The replay page's market field: an autocomplete over the New palette's own
//! list and row painter, whose pick is a market and its source together.

use eframe::egui::{self, Key, Modifiers};
use egui_phosphor::regular as icons;
use quantick_feed::plugin::{replay_provider, taken_symbol};
use quantick_ui_model::replay_browser::{is_ask, market_list, while_searching};
use quantick_workspace::market_list::{MarketListing, MarketPalette, MarketRow, SearchState};

use super::BrowserPaint;
use crate::surfaces::market_palette::{LIST_MAX_PX, paint_list};
use crate::theme;

/// The list answers the arrows; egui must not move focus on them.
const LOCKED: egui::EventFilter = egui::EventFilter {
    tab: false,
    horizontal_arrows: true,
    vertical_arrows: true,
    escape: false,
};

const REPAINT_WHILE_SEARCHING: std::time::Duration = std::time::Duration::from_millis(100);

impl BrowserPaint<'_, '_> {
    pub(super) fn draw_market(&mut self, ui: &mut egui::Ui) {
        let id = ui.make_persistent_id("replay_market");
        // A field in another window shows the market and leaves the list of
        // the focused one alone.
        if self.view.background {
            let mut market = self.view.io.get_data.symbol.clone();
            let field = egui::TextEdit::singleline(&mut market).id(id);
            ui.add(field.desired_width(f32::INFINITY));
            return;
        }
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
        let (mut wipe, mut field) = (false, None);
        let right = egui::Layout::right_to_left(egui::Align::Center);
        let row = egui::vec2(ui.available_width(), ui.spacing().interact_size.y);
        ui.allocate_ui_with_layout(row, right, |ui| {
            wipe = ui.button(icons::X).on_hover_text("Clear").clicked();
            let edit = egui::TextEdit::singleline(&mut text)
                .id(id)
                .hint_text(hint)
                .desired_width(ui.available_width());
            field = Some(ui.add(edit));
        });
        let Some(field) = field else {
            return;
        };
        // An emptied field with its list open, ready for another market. The
        // market goes too: its name as the hint would read as not cleared.
        if wipe {
            let provider = self.view.io.get_data.provider.clone();
            self.choose_market(&provider, "");
            self.view.picker = Some(MarketPalette::default());
            self.view.picker_window = Some(ui.ctx().viewport_id());
            ui.memory_mut(|memory| memory.request_focus(id));
            return;
        }
        ui.memory_mut(|memory| memory.set_focus_lock_filter(id, LOCKED));
        // It opens empty, as the New palette does, whenever the field holds
        // the keyboard: a window that was away hands it back with no list.
        if field.has_focus() && self.view.picker.is_none() {
            self.view.picker = Some(MarketPalette::default());
            self.view.picker_window = Some(ui.ctx().viewport_id());
        } else if field.changed() {
            self.view.picker_window = Some(ui.ctx().viewport_id());
            let picker = self.view.picker.get_or_insert_default();
            picker.set_query(&text);
        }
        let Some(picker) = self.view.picker.as_mut() else {
            self.view.held_enter.clear();
            return;
        };
        let named = |provider: &str| replay_provider(provider).1;
        let (state, sources) = (self.session.state(), &self.view.sources);
        let served = |provider: &str| replay_provider(provider).0;
        let mut listing = market_list(state, sources, named, picker.query(), served, taken_symbol);
        // Answers to an older text, or a search not over: both are waiting.
        let answers = self.view.answers_for.as_ref();
        let stale = answers.is_some_and(|(asked, _)| asked != picker.query());
        let mut states = sources.extras.answers.iter().map(|answer| &answer.state);
        let searching = stale
            || answers.is_some_and(|(_, waiting)| *waiting)
            || states.any(|state| *state == SearchState::Searching);
        if searching {
            while_searching(&mut listing, picker.query());
            ui.ctx().request_repaint_after(REPAINT_WHILE_SEARCHING);
        }
        for &delta in &moves {
            picker.move_selection(delta, &listing);
        }
        let entered = field.lost_focus() && ui.input(|input| input.key_pressed(Key::Enter));
        let named_row = |row: &MarketRow| (row.feed_id.clone(), row.symbol.clone());
        let row = picker.selected_row(&listing);
        let listed = !stale && row.is_some_and(|row| !is_ask(row));
        let take = (self.view.held_enter).step(entered, picker.query(), listed, searching);
        // Rows are on show and none is preselected: the list stays for a pick.
        let undecided = row.is_none() && listing.rows().next().is_some();
        let mut picked = (take && !undecided).then(|| row.map(named_row));
        // The field keeps the keyboard while its Enter waits.
        if entered && (!take || undecided) {
            ui.memory_mut(|memory| memory.request_focus(id));
        }
        let (list, mut over, mut clicked) = (field.id.with("list"), false, None);
        if !listing.groups.is_empty() {
            let follow = !moves.is_empty();
            (over, clicked) = draw_list(ui, list, field.rect, picker, &listing, follow);
        }
        if clicked.is_some() {
            picked = Some(clicked.as_ref().map(named_row));
        }
        // Claimed, so the chart under the list keeps what Esc would undo.
        let escaped = crate::popup::take_escape(ui.ctx(), list);
        // Memory's focus: a window the trader left still holds it, and keeps
        // what was typed. Another window taking over drops it in `pump`.
        let held = ui.memory(|memory| memory.has_focus(id));
        if picked.is_some() || escaped || !(held || over) {
            self.view.picker = None;
            self.view.held_enter.clear();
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

/// The list under the field, as wide as it, over the page: whether the
/// pointer is on it, and the row clicked.
fn draw_list(
    ui: &egui::Ui,
    id: egui::Id,
    field: egui::Rect,
    picker: &mut MarketPalette,
    listing: &MarketListing,
    follow: bool,
) -> (bool, Option<MarketRow>) {
    let colors = theme::get(ui.ctx());
    let mut hit = None;
    let area = egui::Area::new(id)
        .order(egui::Order::Foreground)
        .fixed_pos(field.left_bottom())
        .constrain(true);
    let shown = area.show(ui.ctx(), |ui| {
        let frame = egui::Frame::popup(ui.style()).fill(colors.chrome());
        let margins = frame.total_margin().sum().x;
        frame.show(ui, |ui| {
            ui.set_width(field.width() - margins);
            // Else an area keeps the height of its first, shorter list.
            let scroll = egui::ScrollArea::vertical().max_height(LIST_MAX_PX);
            let scroll = scroll.min_scrolled_height(LIST_MAX_PX);
            let selected = |row: &MarketRow| picker.is_selected(listing, row);
            hit = paint_list(ui, scroll, listing, follow, selected);
        });
    });
    let mut clicked = None;
    if let Some((index, submit)) = hit
        && let Some(row) = listing.rows().nth(index)
    {
        picker.select(listing, row);
        clicked = submit.then(|| row.clone());
    }
    let pointer = ui.input(|input| input.pointer.latest_pos());
    let over = pointer.is_some_and(|at| shown.response.rect.contains(at));
    (over, clicked)
}
