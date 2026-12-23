//! Settle the source window's requests and its bounded validation worker each frame.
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
