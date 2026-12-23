//! Settle the script panel's requests and its bounded validation worker each
//! frame, and paint the panel after the dock.
use super::arrangement_host::ArrangementHost;
use crate::surfaces::Surfaces;
use quantick_shell_runtime::workspace_owners::ScriptEditorHost;
use quantick_stores::script_library::ScriptEditorAction;
use quantick_ui_model::indicator_manager::IndicatorManager;
use quantick_ui_model::script_editor_host as host;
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
    let epoch = editor.view.epoch;
    let mut host = ScriptEditorHost {
        state: &mut editor.model_state,
        compilation: &mut editor.view.compilation,
        indicators,
        tabs,
        store,
    };
    for action in actions {
        if let Err(error) = host::apply(&mut host, action) {
            crate::surfaces::toast::note(&mut surfaces.toast, error.to_string(), now);
        }
    }
    if let Some(intent) = host::completion(host.compilation) {
        host::settle(&mut host, intent);
    }
    host::tick(&mut host, epoch, now);
}

/// Paint the script panel, settle the typing it sent and answer the calls it
/// asked for, to run as the trader's hand.
pub(super) fn panel(
    surfaces: &mut Surfaces,
    runtime: &mut super::workspace_runtime::WorkspaceRuntime,
    ui: &mut eframe::egui::Ui,
) -> Vec<quantick_control_wire::command::Invoke> {
    let entries = runtime.indicators.script_library.entries();
    let response =
        crate::surfaces::script_editor::draw_panel(&mut surfaces.script_editor, ui, entries);
    let mut late = quantick_ui_model::late_effects::LateEffects::fold(response.model_effects);
    let actions = std::mem::take(&mut late.script_editor_actions);
    if !actions.is_empty() {
        let (tabs, store) = (&mut runtime.tabs, runtime.workspace.files.layouts_mut());
        let now = quantick_shell_runtime::metrics::instant_now();
        frame(surfaces, &mut runtime.indicators, tabs, store, actions, now);
    }
    late.hand
}
