//! Paints the order-flow settings panel inside the flow pane, right of its price
//! axis, in the chart's own width. What it remembers and decides is
//! [`quantick_workspace::orderflow_panel`]'s; this file holds the shapes, the
//! pointer and the port its named calls come in by.

use eframe::egui;
use quantick_appearance::panel_chrome::BLOCK_GAP_PX;
use quantick_chart::pane_header::HeaderControl;
use quantick_workspace::orderflow_panel::{PANEL_MAX_WIDTH_PX, PANEL_MIN_WIDTH_PX, PanelControl};

use crate::pane_header::{PaintedControls, record};
use crate::panel_chrome;
use crate::shell::Tab;
use quantick_stores::config::FeedCapabilities;
use quantick_workspace::orderflow_panel::{AssetFolds, OrderFlowPanel, PanelSection};

mod page;

/// The title line's words.
const TITLE_SIZE: f32 = 15.0;

/// Whether the tab has the pane its panel attaches to: no flow pane, no gear.
pub(crate) fn flow_pane_shown(tab: &Tab) -> bool {
    if !tab.canvas.column_painted() {
        return tab
            .ui
            .drawn_bands
            .iter()
            .any(|(side, _)| *side == crate::pane::PaneSide::Flow);
    }
    tab.canvas.layout.shows_flow() && !tab.canvas.folds().1
}

/// The panel at `chart`'s right end, when it is open and there is room for a
/// chart beside it; answers the chart that is left.
pub(crate) fn draw(
    tab: &mut Tab,
    ui: &mut egui::Ui,
    chart: egui::Rect,
    folds: &mut AssetFolds,
    (style, capabilities): (&crate::style::ChartStyle, FeedCapabilities),
) -> egui::Rect {
    let lit_theme = crate::theme::get(ui.ctx()).resolved.has_lit_flow();
    let facts = page::facts(&tab.flow_pane, style, capabilities, lit_theme);
    let mut acts = Vec::new();
    let to_page = std::mem::take(&mut tab.ui.flow_page_asked);
    let symbol = tab.core.symbol.as_str();
    let pane = &mut tab.flow_pane;
    let id = pane.core.id;
    let tick_chart = pane.core.series.state.tick_membership().is_some();
    let painted = &mut pane.frame.header_controls;
    // The flow pane keeps a tape; without one there is no panel to seat.
    let Some(view) = pane.core.orderflow.as_mut() else {
        return chart;
    };
    if !view.settings_panel.is_open() {
        return chart;
    }
    if !OrderFlowPanel::fits(chart.width()) {
        painted
            .extend(PanelSection::ALL.map(|at| (HeaderControl::section(at), egui::Rect::NOTHING)));
        return chart;
    }
    let mut seat = ui.new_child(
        egui::UiBuilder::new()
            .id_salt(("orderflow_panel_seat", id))
            .max_rect(chart),
    );
    // An ask for the page ends a section's landing, as a hand on the panel does.
    view.settings_panel.hand_moved(to_page);
    let landing = view.settings_panel.take_request(symbol, folds);
    let mut close = false;
    let mut restart_capture = false;
    let shown = egui::Panel::right(egui::Id::unique(("orderflow_panel", id)))
        .default_size(view.settings_panel.width())
        .size_range(PANEL_MIN_WIDTH_PX..=PANEL_MAX_WIDTH_PX)
        .frame(panel_chrome::line_inside(
            panel_chrome::ground(ui.ctx()),
            |m| m.left = -1,
        ))
        .show(&mut seat, |ui| {
            close = title_line(ui, symbol, painted);
            ui.add_space(BLOCK_GAP_PX);
            let (top, gap) = (ui.cursor().top(), ui.spacing().item_spacing.y);
            egui::ScrollArea::vertical()
                .id_salt("orderflow_panel_scroll")
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    if to_page {
                        ui.scroll_to_cursor(Some(egui::Align::TOP));
                    }
                    if let Some(facts) = &facts {
                        let lights = view.settings_panel.lights_on();
                        let samples = (view.look(), view.cached_config(), lights);
                        page::draw(ui, facts, &samples, &mut acts);
                        ui.add_space(BLOCK_GAP_PX);
                    }
                    for section in PanelSection::ALL {
                        let open = folds.section_open(symbol, section);
                        let state = view.panel_section_state(section);
                        let (toggled, restart) = panel_chrome::block(ui, |ui| {
                            section_block(
                                ui,
                                section,
                                open,
                                &state,
                                |ui| match section {
                                    PanelSection::L2 => view.draw_l2_tab(ui),
                                    PanelSection::Bubbles => view.draw_bubbles_tab(ui, tick_chart),
                                },
                                landing.map(|asked| (asked, top, gap)),
                                painted,
                            )
                        });
                        ui.add_space(BLOCK_GAP_PX);
                        restart_capture |= restart;
                        if toggled {
                            folds.set(symbol, section, !open);
                        }
                    }
                });
        });
    let left = shown.response.rect.left();
    let moved = ui
        .input(|i| i.pointer.any_down() || crate::widgets::raw_scroll_delta(i) != egui::Vec2::ZERO);
    view.settings_panel
        .hand_moved(moved && ui.rect_contains_pointer(shown.response.rect));
    view.settings_panel
        .remember_width(shown.response.rect.width());
    if close {
        view.settings_panel.close();
    }
    if restart_capture {
        tab.restart_book_capture();
    }
    tab.ui.flow_page_acts.append(&mut acts);
    chart.with_max_x(left)
}

/// "ORDER FLOW · <symbol>" and ×; answers whether × was clicked.
fn title_line(ui: &mut egui::Ui, symbol: &str, painted: &mut PaintedControls) -> bool {
    panel_chrome::title_plate(ui, |ui| {
        ui.horizontal(|ui| {
            let words = egui::RichText::new(format!("ORDER FLOW · {symbol}")).size(TITLE_SIZE);
            ui.add(egui::Label::new(words).truncate().selectable(false));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let close = ui.small_button("×").on_hover_text("close the panel");
                let control = HeaderControl::Settings(PanelControl::Close);
                record(ui, control, close.rect, painted);
                close.clicked()
            })
            .inner
        })
        .inner
    })
}

/// One section under its band, its state on the band's right. Answers
/// whether the band was clicked, and what its body answered.
fn section_block(
    ui: &mut egui::Ui,
    section: PanelSection,
    open: bool,
    state: &str,
    body: impl FnOnce(&mut egui::Ui) -> bool,
    landing: Option<(PanelSection, f32, f32)>,
    painted: &mut PaintedControls,
) -> (bool, bool) {
    let id = ui.make_persistent_id(("orderflow_panel_section", section.id()));
    let title = section.title().to_uppercase();
    let (header, body) = panel_chrome::band(ui, id, (&title, state), open, body);
    if quantick_workspace::orderflow_panel::still_landing(landing, section, header.rect.top()) {
        header.scroll_to_me(Some(egui::Align::TOP));
        ui.ctx().request_repaint();
    }
    let seen = Some(header.rect).filter(|rect| ui.clip_rect().contains_rect(*rect));
    painted.push((
        HeaderControl::section(section),
        seen.unwrap_or(egui::Rect::NOTHING),
    ));
    (header.clicked(), body.unwrap_or(false))
}
