//! Settle the script panel's requests and its bounded validation worker each
//! frame, and paint the panel after the dock.
use super::arrangement_host::ArrangementHost;
use crate::surfaces::Surfaces;
use quantick_shell_runtime::indicator_ops::focused_editor_pane;
use quantick_shell_runtime::workspace_owners::ScriptEditorHost;
use quantick_stores::script_library::ScriptEditorAction;
use quantick_ui_model::indicator_manager::IndicatorManager;
use quantick_workspace::layout_store::LayoutStore;
use std::time::Instant;

pub(super) fn frame(
    surfaces: &mut Surfaces,
    indicators: &mut IndicatorManager,
    tabs: &mut ArrangementHost,
    store: &mut LayoutStore,
    actions: Vec<ScriptEditorAction>,
    now: Instant,
) {
    let editor = &mut surfaces.script_editor;
    let epoch = *editor.view.epoch.get_or_insert(now);
    let mut host = ScriptEditorHost {
        state: &mut editor.model_state,
        compilation: &mut editor.view.compilation,
        indicators,
        tabs,
        store,
    };
    for error in host.frame(actions, epoch, now) {
        crate::surfaces::toast::note(&mut surfaces.toast, error.to_string(), now);
    }
}

/// Paint the script panel, settle the typing it sent and answer the calls it
/// asked for, to run as the trader's hand.
pub(super) fn panel(
    surfaces: &mut Surfaces,
    runtime: &mut super::workspace_runtime::WorkspaceRuntime,
    ui: &mut eframe::egui::Ui,
) -> Vec<quantick_control_wire::command::Invoke> {
    let entries = runtime.indicators.script_library.entries();
    let editor = &mut surfaces.script_editor;
    let open = editor.model_state.editor().document.as_ref();
    let charts = open.map(|file| focused_editor_pane(runtime).charts(&file.id));
    let charts = charts.unwrap_or_default();
    let response = crate::surfaces::script_editor::draw_panel(editor, ui, entries, charts);
    let mut late = quantick_ui_model::late_effects::LateEffects::fold(response.model_effects);
    let actions = std::mem::take(&mut late.script_editor_actions);
    if !actions.is_empty() {
        let (tabs, store) = (&mut runtime.tabs, runtime.workspace.files.layouts_mut());
        let now = quantick_shell_runtime::metrics::instant_now();
        frame(surfaces, &mut runtime.indicators, tabs, store, actions, now);
    }
    late.hand
}
