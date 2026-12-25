//! Adapt domain snapshots and execute registered window-menu effects.
use crate::app::{
    QuantickApp,
    menu_bar::{MenuCommand, MenuDoor},
};
use eframe::egui;
use quantick_control_wire::strategy_describe;
use quantick_control_wire::window_menu::{self as menu, RowId};
use quantick_control_wire::workspace;
use quantick_control_wire::{orderflow_settings::open_section, settings_sections::DeskAct};
use quantick_session::window_act::WindowAct;
use quantick_ui_model::chrome_menu_bar::{Action, Snapshot, Workspace};
use quantick_ui_model::command::window_act_of_row;
use quantick_ui_model::strategy_describe::conversation::Provider as _;

use crate::toolrail::ToolRailExt as _;
pub(in crate::app) fn draw(
    app: &mut QuantickApp,
    ctx: &egui::Context,
    commands: &mut Vec<MenuCommand>,
) {
    let door = match app.chrome.window_menu.door() {
        MenuDoor::Kebab => app.chrome.title_bar.control_rect(menu::KEBAB_CONTROL),
        MenuDoor::Toolbar => app.chrome.window_menu.toolbar_door,
    };
    let scope = app.runtime.tabs.windows().presented().0;
    app.surfaces
        .retain_slot_scopes(quantick_ui_model::Slot::MenuBar, |scope| {
            app.runtime
                .tabs
                .windows()
                .window(quantick_workspace::arrangement::windows::WindowId(scope))
                .is_some()
        });
    let snapshot = snapshot(app, ctx);
    app.surfaces.update_scoped(
        scope,
        crate::surfaces::HostIntent::ChromeMenuBar(Box::new(
            quantick_ui_model::chrome_menu_bar::Intent::Refresh(Box::new(snapshot)),
        )),
    );
    let view = app.surfaces.chrome_menu_bar.scoped(scope).1;
    view.door = door;
    view.shortcuts = crate::app::menu_bar::menu_shortcuts(ctx);
    let response = app.surfaces.draw_slot_scoped(
        scope,
        quantick_ui_model::Slot::MenuBar,
        &mut crate::surfaces::ViewContext { ctx, ui: None },
    );
    for effect in response.model_effects {
        if let quantick_ui_model::HostEffect::ChromeMenuBar(effect) = effect {
            if effect.closed {
                app.chrome.window_menu.close();
            }
            for action in effect.actions {
                settle(action, app.runtime.tabs.active_id(), commands);
            }
        }
    }
}
fn snapshot(app: &QuantickApp, ctx: &egui::Context) -> Snapshot {
    if !app.chrome.window_menu.is_open_on(ctx.viewport_id()) {
        return Snapshot::default();
    }
    let tab = app.active_tab();
    let book = app.runtime.workspace.files.book().book();
    let tab_id = app.runtime.tabs.active_id();
    let (name, modified) = app.runtime.workspace.files.book().tab_row(tab_id);
    let followers = book.save_to_preview(tab_id).unwrap_or_default();
    let workspace = Workspace {
        name,
        can_save: modified || book.captures_inherited_bars(tab_id),
        symbol: tab.core.symbol.clone(),
        autosave: book.autosave(),
        followers: quantick_ui_model::tab_record::symbols_of(&app.runtime.tabs, &followers),
        choices: book
            .list()
            .into_iter()
            .map(|row| {
                (
                    row.name,
                    quantick_ui_model::tab_record::symbols_of(&app.runtime.tabs, &row.tabs)
                        .join(", "),
                )
            })
            .collect(),
    };
    let mut selected_rows = Vec::new();
    for id in [RowId::DockL2, RowId::DockBubbles] {
        if let Some(section) = menu::panel_section_of(id)
            && menu::panel_row_selected(
                &tab.tape().settings_panel,
                app.runtime.tabs.panel_folds(),
                &tab.core.symbol,
                section,
            )
        {
            selected_rows.push(id);
        }
    }
    let layout = app.runtime.layout_state();
    Snapshot {
        open: app.chrome.window_menu.is_open_on(ctx.viewport_id()),
        door: app.chrome.window_menu.door(),
        keyboard: app.chrome.window_menu.keyboard,
        chart_shown: !app.chrome.title_bar.surface.is_home(),
        replaying: tab.link.replay.is_some(),
        startup_saved: app.runtime.workspace.files.session().saved(),
        save_on_exit: app.runtime.workspace.files.session().save_on_exit(),
        describe_available: app.surfaces.strategy_describe.view.worker.available(),
        dock_visible: app.surfaces.dock.visible(),
        selected_rows,
        flow_pane_shown: crate::orderflow_panel::flow_pane_shown(tab),
        toolbox_dock: app
            .surfaces
            .toolrail
            .visible()
            .then(|| app.surfaces.toolrail.dock()),
        dock_tab: app.surfaces.dock.tab(),
        workspace,
        layouts: layout
            .layouts()
            .layouts()
            .iter()
            .map(|layout| (layout.id, layout.name.clone()))
            .collect(),
        active_layout: Some(layout.focused_pane_layout()),
        preset: tab.canvas.layout.preset().id.into(),
        context_column: tab.canvas.layout.shows_time() && tab.canvas.layout.shows_flow(),
        context_collapsed: !tab.shows_context_charts(),
        context_panes: tab.pane_count().saturating_sub(1),
        legend_collapsed: tab.focused_pane().legend_collapsed,
        legend_side: tab
            .shows_context_charts()
            .then(|| tab.focused_side().title()),
        has_legend: !tab.focused_pane().indicators.all().is_empty(),
        recent: app
            .runtime
            .workspace
            .files
            .recent_on_disk()
            .iter()
            .map(|path| (path.clone(), quantick_stores::bundle::recent_label(path)))
            .collect(),
    }
}
fn settle(action: Action, tab: u64, commands: &mut Vec<MenuCommand>) {
    use crate::layout_strip::StripAction;
    let command = match action {
        Action::DescribeStrategy => MenuCommand::Invoke(strategy_describe::open()),
        Action::Row(id) => return settle_row(id, tab, commands),
        Action::Window(id) => MenuCommand::window(WindowAct::Open(id)),
        Action::Workspace(command) => MenuCommand::Workspace(command),
        Action::SaveOnExit(on) => MenuCommand::Desk(DeskAct::SetReopen(on)),
        Action::SwitchLayout(id) => MenuCommand::Strip(StripAction::Switch(id)),
        Action::CreateLayout => MenuCommand::Strip(StripAction::Create),
        Action::RenameLayout(id) => MenuCommand::Strip(StripAction::BeginRename(id)),
        Action::DeleteLayout(id) => MenuCommand::Strip(StripAction::Delete(id)),
        Action::Preset(id) => MenuCommand::Invoke(workspace::apply_preset(id)),
        Action::ContextCharts => MenuCommand::ToggleContextCharts,
        Action::MoveChart { from, to } => MenuCommand::Invoke(workspace::move_chart(from, to)),
        Action::Legend => MenuCommand::window(WindowAct::ToggleLegend),
        Action::Recent(path) => MenuCommand::OpenRecentDesk(path),
    };
    commands.push(command);
}
fn settle_row(id: RowId, tab: u64, commands: &mut Vec<MenuCommand>) {
    use quantick_control_wire::settings_sections::SettingsSection;
    if let Some(section) = menu::panel_section_of(id) {
        commands.push(MenuCommand::Invoke(open_section(tab, section)));
        return;
    }
    if let Some(act) = window_act_of_row(id) {
        commands.push(MenuCommand::window(act));
        return;
    }
    let command = match id {
        RowId::SaveDesk => MenuCommand::Desk(DeskAct::Save("menu")),
        RowId::Alerts => MenuCommand::Invoke(quantick_control_wire::alerts::open()),
        RowId::Settings => MenuCommand::settings(SettingsSection::Display),
        RowId::ResetStartupDesk => MenuCommand::Desk(DeskAct::Forget { saved_only: false }),
        RowId::RevealDesk => MenuCommand::RevealDesk,
        RowId::ExportDesk => MenuCommand::Desk(DeskAct::PickExport),
        RowId::ImportDesk => MenuCommand::Desk(DeskAct::PickImport),
        _ => return,
    };
    commands.push(command);
}
