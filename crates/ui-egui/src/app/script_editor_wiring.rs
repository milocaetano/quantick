//! Bind editor requests and its bounded validation worker to existing chart slots.
use super::arrangement_host::ArrangementHost;
use super::indicator_wiring::IndicatorWiring;
use super::workspace_runtime::WorkspaceRuntime;
use crate::surfaces::Surfaces;
use quantick_control_wire::indicator_host::IndicatorRefusal;
use quantick_control_wire::script_editor::NumericValue;
use quantick_shell_runtime::indicator_ops as ops;
use quantick_stores::script_library::{ScriptDocument, ScriptEditorAction, ScriptLibraryPort};
use quantick_ui_model::script_editor::{Effect, Intent};
use quantick_ui_model::script_editor_host::{self as host, EditorHost, FocusedPane};
use quantick_ui_model::tab_layout::Tabs;
use quantick_ui_model::{error::ModelError, indicator_manager::IndicatorManager};
use quantick_workspace::layout_store::LayoutStore;
use std::time::Instant;

/// The active tab's focused pane, as the editor reads it.
pub(super) fn focused(runtime: &WorkspaceRuntime) -> FocusedPane<'_, Tabs<&ArrangementHost>> {
    ops::focused_editor_pane(runtime)
}

pub(super) fn set_numeric_input(
    wiring: &mut IndicatorWiring<'_>,
    id: &str,
    name: &str,
    value: NumericValue,
) -> Result<(), IndicatorRefusal> {
    let surfaces = &*wiring.surfaces;
    let editor = surfaces.script_editor.model_state.editor();
    let settings_open = (surfaces.indicator_settings.model_state.dialog()).is_some();
    let focused = focused(wiring.runtime);
    let (target, values) = focused.numeric_input(editor, settings_open, id, name, &value)?;
    wiring.apply_indicator_settings_change(quantick_ui_model::indicator_settings::Change::Inputs {
        target,
        values,
        commit: true,
    });
    Ok(())
}

pub(super) fn add_to_chart(
    wiring: &mut IndicatorWiring<'_>,
    id: &str,
) -> Result<(), IndicatorRefusal> {
    if let Some(index) = ops::library_script_to_add(wiring.runtime, id)? {
        wiring.add_library_script_at(index);
    }
    Ok(())
}

impl IndicatorWiring<'_> {
    pub(super) fn editor(&mut self) -> EditorWiring<'_> {
        let runtime = &mut *self.runtime;
        EditorWiring {
            surfaces: &mut *self.surfaces,
            indicators: &mut runtime.indicators,
            tabs: &mut runtime.tabs,
            store: runtime.workspace.files.layouts(),
        }
    }
}

/// The editor's host: its surface, the library and registry, the panes.
pub(super) struct EditorWiring<'a> {
    pub(super) surfaces: &'a mut Surfaces,
    pub(super) indicators: &'a mut IndicatorManager,
    pub(super) tabs: &'a mut ArrangementHost,
    pub(super) store: &'a LayoutStore,
}

impl EditorHost for EditorWiring<'_> {
    #[expect(clippy::unreachable, reason = "the editor routes only its own effects")]
    fn update(&mut self, intent: Intent) -> Vec<Effect> {
        let effects = self.surfaces.script_editor.update(intent).model_effects;
        effects
            .into_iter()
            .flat_map(|effect| {
                let quantick_ui_model::HostEffect::ScriptEditor(effects) = effect else {
                    unreachable!("editor effect route")
                };
                effects
            })
            .collect()
    }
    fn library(&mut self) -> &mut dyn ScriptLibraryPort {
        &mut self.indicators.script_library
    }
    fn observe_saved(&mut self, document: &ScriptDocument) {
        let indicators = &mut *self.indicators;
        host::observe_saved(
            &indicators.script_library,
            &mut indicators.registry,
            document,
        );
    }
    fn publish(&mut self, document: &ScriptDocument) {
        let registry = &self.indicators.registry;
        host::publish(&mut Tabs(&mut *self.tabs), registry, self.store, document);
    }
    fn validate(&mut self, revision: u64, document: ScriptDocument) -> Result<(), ModelError> {
        self.surfaces.script_editor.view.compilation =
            Some(ops::spawn_script_validator(revision, document)?);
        Ok(())
    }
}

pub(super) fn frame(
    surfaces: &mut Surfaces,
    indicators: &mut IndicatorManager,
    tabs: &mut ArrangementHost,
    store: &LayoutStore,
    actions: Vec<ScriptEditorAction>,
    now: Instant,
) {
    let mut host = EditorWiring {
        surfaces,
        indicators,
        tabs,
        store,
    };
    for action in actions {
        if let Err(error) = host::apply(&mut host, action) {
            crate::surfaces::toast::note(&mut host.surfaces.toast, error.to_string(), now);
        }
    }
    let view = &mut host.surfaces.script_editor.view;
    if let Some(intent) = host::completion(&mut view.compilation) {
        host::settle(&mut host, intent);
    }
    let epoch = host.surfaces.script_editor.view.epoch;
    host::tick(&mut host, epoch, now);
}
