//! Calendar-shaped date filtering for the paper-trading surfaces.
//!
//! One date law for every trade surface. The ledger stamps a row, the
//! report highlights a day and the range filter cuts a window — all three
//! ask this module, so a trade can never sit under one date in the sidebar
//! and another in the calendar.
//!
//! Dates here are *civil* dates in the chart's display timezone, not UTC.
//! A trade printed at 21:30 UTC belongs to the previous day for everyone
//! west of Greenwich, and the ledger already renders its clock that way;
//! a UTC-dated calendar would highlight a day the trader never traded.
//!
//! The module is pure below its one `draw_month` entry point: civil-date
//! conversion, the day index and the selection state machine are plain
//! functions over plain values, which is what makes them testable without
//! a window.

use eframe::egui;
use egui_phosphor::regular as icons;

use crate::paper_chrome::fmt_signed_points;
use crate::scene_painter::{self, boxed};
use crate::theme;
use quantick_engine::civil::TzOffset;
use quantick_paper::report::calendar_scene::{self, DayCellInput};

// Re-export the shared civil-date types and formatting for app consumers.
// Selection parsing lives with the calendar policy in `quantick-paper`.
pub(crate) use quantick_engine::civil::{CivilDate, WEEK_DAYS, weekday_abbr};

/// Rows a month grid always paints. Six is the worst case (a 31-day month
/// starting on a Sunday), and painting a fixed six keeps the calendar from
/// resizing the report window as the user pages through months.
const MONTH_GRID_ROWS: usize = 6;

/// Today's civil date on the display clock. The app layer may read a wall
/// clock — the engine and the pure modules may not — and this is the one
/// place it does so for a date: the calendar's fallback when no saved
/// trade names a month to open on.
pub(crate) fn today(tz: TzOffset) -> CivilDate {
    let now_ms = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|elapsed| i64::try_from(elapsed.as_millis()).unwrap_or(0))
        .unwrap_or(0);
    CivilDate::from_ms(now_ms, tz)
}

pub(crate) use quantick_paper::report::calendar::{DayFace, DayIndex, month_name};

/// Paint the month and return the clicked civil day. `month` is the month
/// on screen, paged here; `picked` says which days to fill.
pub(crate) fn draw_month(
    ui: &mut egui::Ui,
    index: &DayIndex,
    month: &mut Option<CivilDate>,
    picked: &dyn Fn(CivilDate) -> bool,
    face: DayFace,
    cell: egui::Vec2,
    fallback: CivilDate,
) -> Option<CivilDate> {
    let palette = theme::get(ui.ctx());
    let cell = cell * palette.resolved.typography.layout_scale();
    // `fallback` comes from the caller because this module is deliberately
    // clock-free. Without it an empty index fell back to epoch zero and
    // opened the grid on January 1970 — a month nobody asked about.
    let anchor = month
        .or_else(|| index.last().map(CivilDate::month_start))
        .unwrap_or_else(|| fallback.month_start());
    *month = Some(anchor);
    let (year, month_number, _) = anchor.ymd();
    let mut action = None;

    ui.horizontal(|ui| {
        if ui
            .small_button(icons::CARET_LEFT)
            .on_hover_text("previous month")
            .clicked()
        {
            *month = Some(anchor.offset_months(-1));
        }
        ui.label(
            egui::RichText::new(format!("{} {year:04}", month_name(month_number)))
                .color(palette.text_primary())
                .monospace(),
        );
        if ui
            .small_button(icons::CARET_RIGHT)
            .on_hover_text("next month")
            .clicked()
        {
            *month = Some(anchor.offset_months(1));
        }
        ui.separator();
        if let Some(newest) = index.last()
            && ui
                .small_button(icons::CLOCK_COUNTER_CLOCKWISE)
                .on_hover_text("jump to the newest day that holds a trade")
                .clicked()
        {
            *month = Some(newest.month_start());
        }
        // No clear button here: the row above the grid already carries one,
        // and two identical controls a hand-width apart invite the wrong
        // click — the same reason the Source filter does not spell its
        // third option "All".
    });

    // The grid starts on the Monday on or before the 1st, so every month
    // paints the same seven columns under the same seven labels.
    let first_cell = anchor.offset_days(-anchor.weekday());
    let grid_width = cell.x * WEEK_DAYS as f32;
    ui.allocate_ui(
        egui::vec2(grid_width, cell.y * (MONTH_GRID_ROWS as f32 + 1.0)),
        |ui| {
            ui.spacing_mut().item_spacing = egui::vec2(0.0, 0.0);
            ui.horizontal(|ui| {
                for weekday in 0..WEEK_DAYS {
                    let (rect, _) = ui.allocate_exact_size(
                        egui::vec2(cell.x, cell.y * 0.7),
                        egui::Sense::hover(),
                    );
                    let prims =
                        calendar_scene::weekday_header_scene(boxed(rect), weekday_abbr(weekday));
                    scene_painter::paint(ui.painter(), egui::Pos2::ZERO, &prims, &palette);
                }
            });
            for row in 0..MONTH_GRID_ROWS {
                ui.horizontal(|ui| {
                    for column in 0..WEEK_DAYS {
                        let date = first_cell.offset_days(row as i64 * WEEK_DAYS + column);
                        if draw_day_cell(ui, date, anchor, index, picked(date), face, cell) {
                            action = Some(date);
                        }
                    }
                });
            }
        },
    );
    action
}

/// One day cell; returns whether it was clicked. A cell for a day with no
/// trades is still clickable — picking an empty day is a legitimate
/// question, and the report answers it by saying the day is empty rather
/// than by refusing the click.
fn draw_day_cell(
    ui: &mut egui::Ui,
    date: CivilDate,
    month_anchor: CivilDate,
    index: &DayIndex,
    picked: bool,
    face: DayFace,
    cell: egui::Vec2,
) -> bool {
    let palette = theme::get(ui.ctx());
    let (rect, response) = ui.allocate_exact_size(cell, egui::Sense::click());
    if !ui.is_rect_visible(rect) {
        return response.clicked();
    }
    let in_month = date.same_month(month_anchor);
    let stat = index.stat(date);
    let (_, _, day) = date.ymd();
    let scene = calendar_scene::day_cell_scene(
        DayCellInput {
            bounds: boxed(rect),
            day,
            in_month,
            picked,
            hovered: response.hovered(),
            face,
            stat,
        },
        &palette.resolved,
    );
    scene_painter::paint(ui.painter(), egui::Pos2::ZERO, &scene.prims, &palette);
    if let Some(figure) = scene.figure {
        let [left, top, right, bottom] = scene.body;
        let body = egui::Rect::from_min_max(egui::pos2(left, top), egui::pos2(right, bottom));
        let clipped = ui.painter().with_clip_rect(body);
        scene_painter::paint(&clipped, egui::Pos2::ZERO, &[figure], &palette);
    }
    // Built only for the cell under the pointer. Formatting all forty-two
    // every frame was ~2500 allocations a second on the thread that paints
    // the chart, for text at most one of them will ever show.
    let response = response.on_hover_ui(|ui| {
        ui.label(match stat {
            // The same signed-points spelling the ledger and the tiles use
            // — a day cannot net "+12.3456789" here and "+12.35" there.
            Some(stat) => format!(
                "{} · {} trade(s) · {} pts · {} win",
                date.iso(),
                stat.trades,
                fmt_signed_points(stat.net),
                stat.wins,
            ),
            None => format!("{} · no trades", date.iso()),
        });
    });
    response.clicked()
}
