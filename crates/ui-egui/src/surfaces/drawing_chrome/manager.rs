//! The object manager: a non-modal list of every drawing with the named
//! per-object actions.
//!
//! It sends the same store commands the inspector and the keyboard do —
//! nothing here re-implements lock or delete rules. It is also the only place
//! a mark clamped to the edge of the series can be *found*: an off-series
//! object may be nowhere near the window the trader is looking at.

use eframe::egui;

use super::object_row::{delete_all_question, object_row};
use super::{
    Chrome, DRAWING_MANAGER_DEFAULT_POSITION, DRAWING_MANAGER_GAP_PX, DrawingChromeAsk, DrawingEnv,
    INSPECTOR_DEFAULT_WIDTH_PX, INSPECTOR_FALLBACK_HEIGHT_PX, MANAGER_AREA_ID, clamp_into_chart,
};
use crate::toolrail::ToolboxDock;
use quantick_ui_model::pane_menu_apply::objects_ask;

/// Where the object manager opens: one gap inboard of the rail's inner edge,
/// aligned with the rail's leading end, clamped into the chart — beside the
/// button that opened it in all four docks.
fn target_position(
    ctx: &egui::Context,
    chart: Option<egui::Rect>,
    dock: ToolboxDock,
) -> Option<egui::Pos2> {
    let chart = chart?;
    let size = ctx
        .memory(|memory| memory.area_rect(egui::Id::unique(MANAGER_AREA_ID)))
        .map_or(
            egui::vec2(INSPECTOR_DEFAULT_WIDTH_PX, INSPECTOR_FALLBACK_HEIGHT_PX),
            |rect| rect.size(),
        );
    let gap = DRAWING_MANAGER_GAP_PX;
    let position = match dock {
        ToolboxDock::Left | ToolboxDock::Top => egui::pos2(chart.left() + gap, chart.top() + gap),
        ToolboxDock::Bottom => egui::pos2(chart.left() + gap, chart.bottom() - gap - size.y),
    };
    Some(clamp_into_chart(position, size, chart))
}

/// Draw this frame.
pub(crate) fn draw(
    chrome: &mut Chrome,
    ctx: &egui::Context,
    env: &DrawingEnv<'_>,
) -> DrawingChromeAsk {
    let mut ask = DrawingChromeAsk::default();
    if !chrome.manager.open {
        chrome.emit(super::Intent::ManagerFrame { visible: false });
        return ask;
    }
    let just_opened = !chrome.manager.was_open;
    chrome.emit(super::Intent::ManagerFrame { visible: true });
    #[cfg(test)]
    chrome.view.manager_rects.clear();
    let mut open = true;
    let mut confirm_delete_all = chrome.manager.confirm_delete_all;
    let rows = env.manager_rows;
    let count = rows.len();
    let authored = env.authored_objects;
    let mut window = egui::Window::new("Drawn objects")
        .id(egui::Id::unique(MANAGER_AREA_ID))
        .open(&mut open)
        .default_pos(DRAWING_MANAGER_DEFAULT_POSITION)
        .default_width(crate::popup::window_width(ctx, INSPECTOR_DEFAULT_WIDTH_PX))
        .collapsible(false)
        // Resizable, with the list scrolling below (audit M13): thirty
        // objects used to grow the window past the screen and put the footer
        // out of reach.
        .resizable(true);
    if just_opened
        && let Some(position) = target_position(ctx, env.facts.focused_chart_area, env.toolbox_dock)
    {
        window = window.current_pos(position);
    }
    window.show(ctx, |ui| {
        if count == 0 {
            ui.label("No drawings yet.");
        }
        // One gesture back from an assistant that drew too much. It appears
        // only when there is something to take back, names the number, and is
        // a single undo entry.
        if authored > 0 {
            if ui
                .button(format!("Remove {authored} object(s) placed for you"))
                .on_hover_text(
                    "Removes every object an assistant placed on this chart. Ctrl+Z brings them back.",
                )
                .clicked()
            {
                ask.sweep_authored = true;
            }
            ui.add_space(4.0);
        }
        egui::ScrollArea::vertical()
            .auto_shrink([false, true])
            .show(ui, |ui| {
                // Walked in reverse: the manager lists top-most first, the
                // same order hit-testing resolves overlap.
                for row in rows.iter().rev() {
                    let (action, rects) = object_row(ui, row);
                    if let Some(action) = action {
                        ask.merge(objects_ask(env.store, action));
                    }
                    #[cfg(test)]
                    chrome.view.manager_rects.extend(
                        rects
                            .into_iter()
                            .map(|(label, rect)| (row.index, label, rect)),
                    );
                    #[cfg(not(test))]
                    let _ = rects;
                }
            });
        ui.separator();
        if confirm_delete_all && count > 0 {
            if let Some(delete) = delete_all_question(ui, count) {
                ask.delete_all = delete;
                confirm_delete_all = false;
            }
        } else {
            confirm_delete_all = false;
            ui.horizontal(|ui| {
                if ui.button("Show all").clicked() {
                    ask.show_all = true;
                }
                if ui.button("Unlock all").clicked() {
                    ask.unlock_all = true;
                }
                if count > 0 && ui.button("Delete all…").clicked() {
                    confirm_delete_all = true;
                }
            });
        }
    });
    chrome.emit(super::Intent::ManagerAnswer {
        open,
        confirm_delete_all,
    });
    ask
}

#[cfg(test)]
#[path = "manager_tests.rs"]
mod manager_tests;
