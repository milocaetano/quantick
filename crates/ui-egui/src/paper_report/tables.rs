//! Everything in the report window that is a number in a box.
//!
//! The three headline tiles, the trade list and the three grids. They share
//! one property worth the module: each takes a finished
//! [`PerformanceReport`] or [`ReportView`] and paints it, so none of them can
//! change a number - an auditor comparing the window against the journal
//! reads the report's arithmetic elsewhere and only the layout here.

use eframe::egui;
use egui_phosphor::regular as icons;
use quantick_paper::format::exit_reason_word;
use quantick_paper::report::PerformanceReport;
use quantick_paper::report::metric_rows::{metric_rows, side_rows};
use quantick_paper::report::row_scene::{
    ListCells, ListRow, Tile, list_row_scene, list_widths, tiles,
};

use super::{HEADLINE_FONT_PX, REPORT_LIST_MAX_H_PX, ReportView, TILE_GUTTER_PX};
use crate::paper_chrome::{caption, financial_text, fmt_signed_points};
use crate::scene_painter::{self, FontMeasure};
use crate::theme;

/// The three headline tiles: NET (the one coloured number in the window),
/// WIN RATE, PROFIT FACTOR — each with its denominator under it, so every
/// tile is a self-explaining fact rather than a floating statistic.
pub(super) fn draw_report_tiles(ui: &mut egui::Ui, view: &ReportView) {
    let palette = theme::get(ui.ctx());
    let font = palette.mono_font(HEADLINE_FONT_PX);
    let needed = ui
        .painter()
        .layout_no_wrap(view.net_text.0.clone(), font, palette.text_primary())
        .size()
        .x
        + 24.0;
    let column = (ui.available_width() - 2.0 * TILE_GUTTER_PX) / 3.0;
    let columns_fit = column >= needed.max(150.0);
    let width = if columns_fit {
        column
    } else {
        ui.available_width()
    };
    let tiles = tiles(view, &palette.resolved);
    let draw = |ui: &mut egui::Ui| {
        ui.spacing_mut().item_spacing.x = TILE_GUTTER_PX;
        for tile in &tiles {
            draw_tile(ui, width, tile);
        }
    };
    if columns_fit {
        ui.horizontal(draw);
    } else {
        ui.vertical(draw);
    }
}

/// One headline tile: caption, hero value with its unit, denominator line.
fn draw_tile(ui: &mut egui::Ui, width: f32, tile: &Tile) {
    let palette = theme::get(ui.ctx());
    crate::panel_chrome::stroke_inside(
        egui::Frame::NONE
            .fill(palette.inset())
            .stroke(egui::Stroke::new(1.0_f32, palette.border()))
            .corner_radius(egui::CornerRadius::same(4))
            .inner_margin(12.0),
    )
    .show(ui, |ui| {
        ui.with_layout(egui::Layout::top_down(egui::Align::Min), |ui| {
            ui.set_width((width - 24.0).max(1.0));
            ui.label(caption(&palette, tile.label));
            ui.label(financial_text(
                &palette,
                &tile.value,
                palette.mono_font(HEADLINE_FONT_PX),
                *palette.get(tile.ink),
            ));
            ui.label(egui::RichText::new(&tile.subline).color(palette.text_support()));
        });
    });
}

/// One trade-list row's height: tall enough for the P&L cell's primary figure
/// above its quieter secondary figure.
const REPORT_LIST_ROW_H_PX: f32 = 32.0;

/// The trades behind the curve: every trade the filters kept, in closing
/// order, each naming its date, instrument, side, round trip, result and
/// why it ended. A performance screen without this is a shape with no
/// story — "I see the chart and the number, but not which trades those
/// were" is exactly the gap it closes.
///
/// Virtualised: the list holds whatever the filters kept — an "All" window
/// can be thousands of trades — and only the rows on screen are ever laid
/// out. Returns whether the section's collapse control was clicked.
pub(super) fn draw_trade_list(
    ui: &mut egui::Ui,
    view: &ReportView,
    open: bool,
    cache: &mut Option<(egui::FontId, f32, f32, Vec<f32>)>,
) -> bool {
    let palette = theme::get(ui.ctx());
    let mut toggled = false;
    ui.horizontal(|ui| {
        ui.label(caption(&palette, "TRADES BEHIND THIS CURVE"));
        ui.label(
            egui::RichText::new(format!("{}", view.report.trades))
                .color(palette.text_muted())
                .small(),
        );
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            let icon = if open {
                icons::CARET_UP
            } else {
                icons::CARET_DOWN
            };
            if ui
                .small_button(icon)
                .on_hover_text(if open {
                    "collapse the trade list"
                } else {
                    "list every trade in this window"
                })
                .clicked()
            {
                toggled = true;
            }
        });
    });
    if !open {
        return toggled;
    }
    let font = palette.mono_font(10.0);
    let scale = palette.layout(1.0);
    let dpi = ui.ctx().pixels_per_point();
    let ctx = ui.ctx().clone();
    let measure = FontMeasure(&ctx, &palette);
    if cache
        .as_ref()
        .is_none_or(|(held_font, held_scale, held_dpi, _)| {
            *held_font != font || *held_scale != scale || *held_dpi != dpi
        })
    {
        let rows = (0..view.rows.len()).map(|ordinal| trade_cells(view, ordinal));
        let widths = list_widths(rows, &palette.resolved, &measure);
        *cache = Some((font, scale, dpi, widths));
    }
    let Some((_, _, _, widths)) = cache.as_ref() else {
        return toggled;
    };
    let width = widths.iter().sum();
    // Wide by nature — ten columns of facts — and long by nature too. It
    // scrolls both ways inside a bounded strip rather than pushing the
    // window wider, clipping a number in half, or growing until the metric
    // grids beneath it are out of reach. Row zero is the header, so it
    // rides the same column grid and the same horizontal scroll.
    let _viewport = egui::ScrollArea::both()
        .id_salt("paper_report_trade_list")
        .scroll_source(egui::scroll_area::ScrollSource::ALL)
        .max_height(REPORT_LIST_MAX_H_PX)
        // Vertically it shrinks to its content: a five-trade window must
        // not reserve the whole strip and push the grids off the screen.
        .auto_shrink([false, true])
        .show_rows(
            ui,
            palette.layout(REPORT_LIST_ROW_H_PX),
            view.rows.len() + 1,
            |ui, range| {
                for index in range {
                    let (rect, response) = ui.allocate_exact_size(
                        egui::vec2(width, palette.layout(REPORT_LIST_ROW_H_PX)),
                        egui::Sense::hover(),
                    );
                    if !ui.is_rect_visible(rect) {
                        continue;
                    }
                    let bounds = [rect.left(), rect.top(), rect.right(), rect.bottom()];
                    let cells;
                    let row = match index.checked_sub(1) {
                        None => ListRow::Header,
                        Some(ordinal) => {
                            cells = trade_cells(view, ordinal);
                            ListRow::Trade(ordinal, &cells)
                        }
                    };
                    let hovered = response.hovered();
                    let resolved = &palette.resolved;
                    let prims = list_row_scene(bounds, &row, hovered, widths, resolved, &measure);
                    scene_painter::paint(ui.painter(), egui::Pos2::ZERO, &prims, &palette);
                    let ListRow::Trade(ordinal, _) = row else {
                        continue;
                    };
                    response.on_hover_text(view.trade_hover(ordinal));
                }
            },
        );
    ui.add_space(6.0);
    #[cfg(any(feature = "harness", test))]
    ui.ctx().data_mut(|data| {
        data.insert_temp(
            egui::Id::unique("report_trade_viewport"),
            _viewport.inner_rect.intersect(ui.clip_rect()),
        )
    });
    toggled
}

#[cfg(test)]
thread_local! { pub(super) static FORMATTED_ROWS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) }; }

fn trade_cells(view: &ReportView, ordinal: usize) -> ListCells {
    #[cfg(test)]
    FORMATTED_ROWS.with(|count| count.set(count.get() + 1));
    view.trade_cells(ordinal)
}

/// The metric grid: one metric per row, the explanation on hover, honest
/// blanks (`—`) where a ratio has no denominator
/// ([`quantick_paper::report::metric_rows`]). Every value here has a
/// structurally fixed sign, so none of them is coloured.
pub(super) fn draw_report_grid(ui: &mut egui::Ui, report: &PerformanceReport) {
    let palette = theme::get(ui.ctx());
    egui::Grid::new("paper_report_grid")
        .num_columns(2)
        .spacing([16.0, 4.0])
        .show(ui, |ui| {
            for (label, value, explain) in metric_rows(report) {
                ui.label(egui::RichText::new(label).color(palette.text_muted()))
                    .on_hover_text(explain);
                ui.label(value);
                ui.end_row();
            }
        });
}

/// Long and short, side by side, with the core metrics in each column.
pub(super) fn draw_side_grid(ui: &mut egui::Ui, report: &PerformanceReport) {
    let palette = theme::get(ui.ctx());
    ui.add_space(8.0);
    ui.label(caption(&palette, "LONG VS SHORT"));
    let side_rows = side_rows();
    egui::Grid::new("paper_report_sides")
        .num_columns(3)
        .spacing([16.0, 4.0])
        .show(ui, |ui| {
            ui.label("");
            ui.label(egui::RichText::new("LONG").color(palette.buy()).small());
            ui.label(egui::RichText::new("SHORT").color(palette.sell()).small());
            ui.end_row();
            for (label, value_of) in &side_rows {
                ui.label(egui::RichText::new(*label).color(palette.text_muted()));
                ui.label(value_of(&report.long));
                ui.label(value_of(&report.short));
                ui.end_row();
            }
        });
}

/// How trades that left one way performed — count and net per exit reason.
pub(super) fn draw_exit_reason_grid(ui: &mut egui::Ui, report: &PerformanceReport) {
    let palette = theme::get(ui.ctx());
    if report.by_exit_reason.is_empty() {
        return;
    }
    ui.add_space(8.0);
    ui.label(caption(&palette, "BY EXIT REASON"));
    egui::Grid::new("paper_report_reasons")
        .num_columns(3)
        .spacing([16.0, 4.0])
        .show(ui, |ui| {
            for reason in &report.by_exit_reason {
                ui.label(
                    egui::RichText::new(exit_reason_word(reason.reason))
                        .color(palette.text_muted()),
                );
                ui.label(format!("{} exit(s)", reason.exits));
                ui.label(format!("{} pts", fmt_signed_points(reason.net_points)));
                ui.end_row();
            }
        });
}
