//! "Open a market", through the shared model/view adapter: `+`, Ctrl+T, Home and
//! `market.palette.open` put it over the chart. The list, the labels and what
//! each key means are `quantick_workspace::market_list`'s; this file reads
//! keys and paints, and the host answers what they ask.

use std::sync::Arc;

use eframe::egui::{self, Color32, FontId, Key, Modifiers, RichText, Ui};
use quantick_workspace::market_list::{
    self as list, BAR_KINDS, MarketRow, PaletteFocus, PaletteKey,
};

#[cfg(test)]
use super::Surface;
use super::{SurfaceEnv, SurfaceResponse, ViewContext};
use crate::scene_painter::{self, FontMeasure, boxed};
use crate::theme;
type Session<'a> = quantick_ui_model::UpdateSession<'a, Model>;
use quantick_ui_model::market_palette::{Intent, Model, scene as palette_scene};

const ID: &str = "market_palette";
const WIDTH_PX: f32 = 640.0;
const TOP_PX: f32 = 56.0;
const ROW_PX: f32 = 36.0;
pub(super) const LIST_MAX_PX: f32 = 380.0;
const RETURN: &str = egui_phosphor::regular::KEY_RETURN;
/// The palette answers Tab and the arrows; egui must not move focus on them.
const LOCKED: egui::EventFilter = egui::EventFilter {
    tab: true,
    horizontal_arrows: true,
    vertical_arrows: true,
    escape: false,
};

pub(crate) type MarketPaletteSurface = super::Adapter<Model, View>;
#[derive(Default)]
pub(crate) struct View;

pub(crate) fn effects(market: Option<list::PaletteIntent>) -> SurfaceResponse {
    SurfaceResponse::effect_if(market.is_some(), super::HostEffect::MarketPalette(market))
}

fn either(flag: bool, yes: Color32, no: Color32) -> Color32 {
    if flag { yes } else { no }
}

fn faint(colors: &theme::Palette, text: impl Into<String>) -> RichText {
    RichText::new(text).small().color(colors.text_faint())
}

const ENTER: PaletteKey = PaletteKey::Enter { background: false };
const ENTER_BEHIND: PaletteKey = PaletteKey::Enter { background: true };
/// The keys the palette takes, in the order it takes them.
const KEYS: [(Modifiers, Key, PaletteKey); 6] = [
    (Modifiers::NONE, Key::ArrowUp, PaletteKey::Up),
    (Modifiers::NONE, Key::ArrowDown, PaletteKey::Down),
    (Modifiers::NONE, Key::Tab, PaletteKey::Tab),
    (Modifiers::COMMAND, Key::Enter, ENTER_BEHIND),
    (Modifiers::NONE, Key::Enter, ENTER),
    (Modifiers::NONE, Key::Delete, PaletteKey::Delete),
];

/// Take this frame's keys before the field sees them, Delete only
/// when `removable`. Shift+Enter is reserved for "open in new window".
fn read_keys(ctx: &egui::Context, removable: bool) -> Vec<PaletteKey> {
    ctx.input_mut(|input| {
        let _reserved = input.consume_key(Modifiers::SHIFT, Key::Enter);
        (KEYS.into_iter())
            .filter(|&(modifiers, key, asked)| {
                (removable || asked != PaletteKey::Delete) && input.consume_key(modifiers, key)
            })
            .map(|(_, _, asked)| asked)
            .collect()
    })
}

/// Keep egui's focus and the palette's stop agreeing ([`list::MarketPalette::settle_focus`]).
fn focus_stop(session: &mut Session<'_>, response: &egui::Response, stop: PaletteFocus) {
    let idle = response.ctx.memory(|memory| memory.focused().is_none());
    session.update(Intent::Focus {
        stop,
        acquired: response.clicked() || response.gained_focus(),
        idle,
    });
    if session.state().request_focus {
        response.request_focus();
    }
    (response.ctx).memory_mut(|memory| memory.set_focus_lock_filter(response.id, LOCKED));
}

type Picked = egui::InnerResponse<Option<String>>;

/// A footer dropdown, amber when the trader changed it: the pick, on its button.
fn dropdown(ui: &mut Ui, id: &str, shown: (&str, bool), options: &[&str]) -> Picked {
    let (colors, width) = (theme::get(ui.ctx()), ui.available_width().min(140.0));
    let text = RichText::new(shown.0).color(either(shown.1, colors.amber(), colors.text_primary()));
    let mut picked = None;
    let combo = egui::ComboBox::from_id_salt(id)
        .selected_text(text)
        .width(width)
        .truncate();
    let button = ui
        .allocate_ui_with_layout(
            egui::vec2(width, ui.spacing().interact_size.y),
            egui::Layout::left_to_right(egui::Align::Center),
            |ui| {
                combo.show_ui(ui, |ui| {
                    for option in options {
                        if ui.selectable_label(*option == shown.0, *option).clicked() {
                            picked = Some((*option).to_owned());
                        }
                    }
                })
            },
        )
        .inner;
    egui::InnerResponse::new(picked, button.response)
}

fn paint_row(ui: &mut Ui, row: &MarketRow, selected: bool) -> egui::Response {
    let colors = theme::get(ui.ctx());
    let size = egui::vec2(ui.available_width(), ROW_PX);
    let (rect, response) = ui.allocate_exact_size(size, egui::Sense::click());
    let measure = FontMeasure(ui.ctx(), &colors);
    let prims = palette_scene::row_scene(boxed(rect), row, selected, &measure);
    scene_painter::paint(&ui.painter_at(rect), egui::Pos2::ZERO, &prims, &colors);
    match &row.hover {
        Some(hover) => response.on_hover_text(hover),
        None => response,
    }
}

/// The list in `scroll`, headings and rows, for the palette and the replay
/// page's market field. `follow`: an arrow key moved the selection, so the
/// list scrolls to it. Answers the row the pointer moved onto or clicked, by
/// its place in the list, and whether it was clicked.
pub(super) fn paint_list(
    ui: &mut Ui,
    scroll: egui::ScrollArea,
    listing: &list::MarketListing,
    follow: bool,
    selected: impl Fn(&MarketRow) -> bool,
) -> Option<(usize, bool)> {
    let colors = theme::get(ui.ctx());
    let moved = ui.input(|input| input.pointer.delta() != egui::Vec2::ZERO);
    let mut hit = None;
    scroll.auto_shrink([false, true]).show(ui, |ui| {
        let mut index = 0;
        for group in &listing.groups {
            ui.label(faint(&colors, group.heading.to_uppercase()));
            for row in &group.rows {
                let selected = selected(row);
                let response = paint_row(ui, row, selected);
                if follow && selected {
                    response.scroll_to_me(None);
                }
                if row.selectable() && ((response.hovered() && moved) || response.clicked()) {
                    hit = Some((index, response.clicked()));
                }
                index += 1;
            }
        }
    });
    hit
}

fn draw_list(ui: &mut Ui, session: &mut Session<'_>, follow: bool) {
    let scroll = egui::ScrollArea::vertical().max_height(LIST_MAX_PX);
    let state = session.state();
    let selected = |row: &MarketRow| state.selected(row);
    let hit = paint_list(ui, scroll, &state.listing, follow, selected);
    if let Some((index, submit)) = hit {
        session.update(Intent::Row { index, submit });
    }
}

/// Bars (kind and size) and Workspace, then what Enter does.
fn draw_footer(ui: &mut Ui, session: &mut Session<'_>, names: &[&str]) {
    let colors = theme::get(ui.ctx());
    // Controls and the variable-length Enter action have independent rows.
    // Each wraps within the measured popup width, including long workspace names.
    if !session.state().palette().commands_mode() {
        ui.horizontal_wrapped(|ui| {
            let ((kind, size), changed) = session.state().bar_parts();
            ui.label(faint(&colors, "BARS"));
            if let Some(kind) = dropdown(ui, "palette_bars", (&kind, changed), &BAR_KINDS).inner {
                session.update(Intent::BarKind(kind));
            }
            let mut typed = size.clone();
            let color = either(changed, colors.amber(), colors.text_primary());
            let field = egui::TextEdit::singleline(&mut typed).desired_width(56.0);
            let field = ui.add(field.text_color(color));
            focus_stop(session, &field, PaletteFocus::Bars);
            if typed != size {
                session.update(Intent::BarSize(typed));
            }
            ui.add_space(14.0);
            ui.label(faint(&colors, "WORKSPACE"));
            if session.state().palette().focus() == PaletteFocus::Workspace {
                ui.visuals_mut().widgets.inactive.bg_stroke =
                    egui::Stroke::new(1.0_f32, colors.accent());
            }
            let shown = session.state().workspace();
            let picked = dropdown(ui, "palette_workspace", (&shown.0, shown.1), names);
            focus_stop(session, &picked.response, PaletteFocus::Workspace);
            if let Some(name) = picked.inner {
                session.update(Intent::Workspace(name));
            }
        });
    }
    ui.horizontal_wrapped(|ui| {
        if session.state().offers_background() {
            ui.label(faint(&colors, format!("Ctrl {RETURN} background")));
        }
        ui.add(egui::Label::new(format!("{}  {RETURN}", session.state().primary_label())).wrap());
    });
}

impl super::View<Model> for View {
    #[cfg(any(feature = "harness", test))]
    fn apply_env_hook(&mut self, _env: &SurfaceEnv<'_>) -> Option<Intent> {
        let query = quantick_feed::hooks::captured::var("QUANTICK_MARKET_PALETTE")?;
        Some(Intent::Open {
            query: if query == "1" { String::new() } else { query },
            switching: None,
        })
    }

    fn paint_updated(
        &mut self,
        session: &mut Session<'_>,
        target: &mut ViewContext<'_>,
        env: Option<&SurfaceEnv<'_>>,
    ) {
        let Some(env) = env else {
            return;
        };
        let ctx = target.context();
        let colors = theme::get(ctx);
        let id = egui::Id::unique(ID);
        let Some(data) = env.markets.filter(|_| session.state().is_open()) else {
            return;
        };
        session.update(Intent::Refresh(Arc::clone(data)));
        let query_id = id.with("query");
        let cursor = egui::TextEdit::load_state(ctx, query_id).and_then(|s| s.cursor.char_range());
        let cursor = cursor.map(|range| (range.primary.index.0, range.secondary.index.0));
        let at_end = list::delete_removes_row(session.state().palette().query(), cursor);
        let keys = read_keys(
            ctx,
            session.state().palette().focus() == PaletteFocus::Field && at_end,
        );
        let (screen, window) = (crate::popup::panel_room(ctx), ctx.content_rect());
        // A press that only dismisses a footer dropdown leaves the palette up.
        let dropdown_open = egui::Popup::is_any_open(ctx);
        // Modal over the whole window, chrome included: a press on the scrim
        // closes the palette as Escape does.
        let scrim = egui::Area::new(id.with("scrim")).order(egui::Order::Foreground);
        let scrim = scrim.fixed_pos(window.min).show(ctx, |ui| {
            let sense = egui::Sense::click_and_drag();
            let (rect, response) = ui.allocate_exact_size(window.size(), sense);
            let prims = quantick_appearance::chrome_scene::modal_scrim(boxed(rect));
            scene_painter::paint(ui.painter(), egui::Pos2::ZERO, &prims, &colors);
            response
        });
        let width = WIDTH_PX.min(screen.width() - 48.0);
        let area = egui::Area::new(id).order(egui::Order::Foreground);
        let at = egui::pos2(screen.center().x - width / 2.0, screen.top() + TOP_PX);
        let shown = area.fixed_pos(at).show(ctx, |ui| {
            let frame = egui::Frame::popup(ui.style()).fill(colors.chrome());
            frame.corner_radius(10.0_f32).show(ui, |ui| {
                ui.set_width(width);
                let mut query = session.state().palette().query().to_owned();
                let field = egui::TextEdit::singleline(&mut query)
                    .id(query_id)
                    .hint_text(list::PLACEHOLDER)
                    .font(FontId::proportional(15.0))
                    .frame(egui::Frame::NONE.inner_margin(egui::Margin::symmetric(4, 2)))
                    .desired_width(f32::INFINITY);
                let field = ui.add(field);
                focus_stop(session, &field, PaletteFocus::Field);
                session.update(Intent::Query(query));
                if let Some(target) = session.state().palette().switch_target() {
                    ui.label(RichText::new(target.caption()).color(colors.text_faint()));
                }
                if let Some(reason) = session.state().palette().refusal() {
                    ui.label(RichText::new(reason).small().color(colors.sell()));
                }
                ui.separator();
                let arrow = |key: &PaletteKey| matches!(key, PaletteKey::Up | PaletteKey::Down);
                let follow = keys.iter().any(arrow);
                session.update(Intent::Keys(keys));
                draw_list(ui, session, follow);
                ui.separator();
                let names: Vec<&str> = data.workspaces.iter().map(String::as_str).collect();
                draw_footer(ui, session, &names);
            });
        });
        // Right above its scrim, whichever was pressed; dropdowns open above.
        ctx.set_sublayer(scrim.response.layer_id, shown.response.layer_id);
        session.update(Intent::Finish {
            escape: crate::popup::take_escape(ctx, id),
            scrim_pressed: crate::popup::scrim_pressed(ctx, scrim.response.layer_id),
            dropdown_open,
        });
    }
}

#[cfg(any(feature = "harness", test))]
quantick_feed::hooks::declare_hooks![
    /// `=<query>`: the **Open a market palette** over the chart at launch, with `<query>` in its
    /// field (`1` for an empty field): the Recent or Start here group and one group per venue when
    /// empty, one Markets group when typed, the no-match heading and its add rows when nothing
    /// matches, the Bars and Workspace selectors and the primary label. Behind the tab strip's `+`
    /// (or Ctrl+T), which a scripted run cannot press; `market.palette.open` opens the same palette
    /// live
    "QUANTICK_MARKET_PALETTE"
];

#[cfg(test)]
#[path = "market_palette_tests.rs"]
mod market_palette_surface_tests;
