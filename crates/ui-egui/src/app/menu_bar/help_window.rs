//! The Help pages the `⋮` menu opens, and which window Settings and Help are on.

use eframe::egui;
use quantick_control_wire::window_menu as menu;
use quantick_control_wire::windows::{ABOUT_WORKSPACES, KEYBOARD_SHORTCUTS};
use quantick_shell_runtime::ui_commands::commands;
use quantick_ui_model::command::{UiCommand, UiCommandPort as _};

use super::super::{GatewayPort as _, QuantickApp};
use super::{
    CLOSE_TAB_SHORTCUT, DOCK_SHORTCUT, HOME_SHORTCUT, LEGEND_SHORTCUT, NEW_TAB_SHORTCUT,
    NEXT_TAB_SHORTCUT, PREVIOUS_TAB_SHORTCUT, REPLAY_SHORTCUT, SAVE_WORKSPACE_SHORTCUT,
    SETTINGS_SHORTCUT, WINDOW_MENU_SHORTCUT, WindowMenuState,
};

const WINDOW_WIDTH_PX: f32 = 420.0;

/// Draw Settings and Help, on the window they opened on. That window may have
/// closed since; the root takes them over, or a call would report a section
/// nobody can see.
pub(super) fn show(app: &mut QuantickApp, ctx: &egui::Context) {
    let menu = &mut app.chrome.window_menu;
    // A page opens on the window that asked, else on the first frame to look.
    if menu
        .windows_viewport
        .is_none_or(|owner| owner == ctx.viewport_id())
        && let Some(page) = quantick_ui_model::chrome_menu_bar::asked_help(&mut app.chrome.windows)
    {
        (menu.help, menu.windows_viewport) = (Some(page), Some(ctx.viewport_id()));
    }
    let owner = menu.windows_viewport;
    let owner_live =
        owner.is_some_and(|id| ctx.input(|input| input.raw.viewports.contains_key(&id)));
    if !owner_live && owner.is_some() && ctx.viewport_id() == egui::ViewportId::ROOT {
        menu.windows_viewport = Some(egui::ViewportId::ROOT);
    }
    if menu.windows_viewport == Some(ctx.viewport_id()) {
        if app.surfaces.settings_window.model_state.shown().is_some() {
            for act in super::super::chrome::settings::draw(&mut app.workspace_calls().bound(), ctx)
            {
                if let Err(error) = commands(app.as_window()).send(UiCommand::Settings(act)) {
                    (app.surfaces.settings_window).update(
                        quantick_ui_model::settings_window::Intent::ThemeFailed(error.message),
                    );
                }
            }
        }
        show_help(&mut app.chrome.window_menu, ctx);
    }
}

fn show_help(menu: &mut WindowMenuState, ctx: &egui::Context) {
    let Some(page) = menu.help else {
        return;
    };
    let mut open = true;
    egui::Window::new(page.label.trim_end_matches('\u{2026}'))
        .id(egui::Id::unique("window_help"))
        .open(&mut open)
        .collapsible(false)
        .resizable(false)
        .default_width(crate::popup::window_width(ctx, WINDOW_WIDTH_PX))
        .show(ctx, |ui| match page.id {
            KEYBOARD_SHORTCUTS => shortcuts_body(ui),
            ABOUT_WORKSPACES => {
                for paragraph in menu::ABOUT_WORKSPACES {
                    ui.label(*paragraph);
                }
            }
            _ => _ = ui.label(format!("quantick {}", env!("CARGO_PKG_VERSION"))),
        });
    if !open {
        menu.help = None;
    }
}

/// Rendered from the constants, never typed by hand, so the page cannot disagree
/// with the keys.
fn shortcuts_body(ui: &mut egui::Ui) {
    let rows = [
        ("Window menu", WINDOW_MENU_SHORTCUT),
        ("Settings", SETTINGS_SHORTCUT),
        ("Open another market", NEW_TAB_SHORTCUT),
        ("Close tab", CLOSE_TAB_SHORTCUT),
        ("Next tab", NEXT_TAB_SHORTCUT),
        ("Previous tab", PREVIOUS_TAB_SHORTCUT),
        ("Home", HOME_SHORTCUT),
        ("Market Replay", REPLAY_SHORTCUT),
        ("Hide panels", DOCK_SHORTCUT),
        ("Indicator legend", LEGEND_SHORTCUT),
        ("Save desk", SAVE_WORKSPACE_SHORTCUT),
    ];
    egui::Grid::new("window_help_shortcuts").show(ui, |ui| {
        for (label, shortcut) in rows {
            ui.label(label);
            ui.label(crate::theme::supporting_text(
                ui,
                super::shortcut_text(ui.ctx(), &shortcut),
            ));
            ui.end_row();
        }
    });
}
