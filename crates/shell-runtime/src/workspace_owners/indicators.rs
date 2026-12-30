//! The indicator owner's control ports over the bound workspace: the picker,
//! the scripts, the source editor and its library, native indicators and the
//! per-indicator guide. An edit persists through the layouts the window's
//! [`LayoutChrome`] lends; whether the settings window is open is its
//! [`WindowChrome`]'s to answer.

use std::sync::mpsc::Receiver;
use std::time::Instant;

use quantick_chart::indicator_session::SlotId;
use quantick_control_handlers::indicator_host::{
    AttachedScript, IndicatorGuidePort, IndicatorPickerPort, NativePort, ScriptEditorPort,
    ScriptsPort,
};
use quantick_control_wire::indicator_host::IndicatorRefusal;
use quantick_control_wire::native_indicator as wire;
use quantick_control_wire::script_editor::{EditorResult, NumericValue};
use quantick_session::tab::Tab;
use quantick_session::tab_shell::TabShell;
use quantick_stores::indicator_picker::{Entry, Picker, Request};
use quantick_stores::indicator_state::SavedIndicator;
use quantick_stores::script_library::{ScriptDocument, ScriptEditorAction, ScriptLibraryPort};
use quantick_ui_model::error::ModelError;
use quantick_ui_model::indicator_layout::IndicatorEdit;
use quantick_ui_model::indicator_manager::IndicatorManager;
use quantick_ui_model::indicator_settings::Change;
use quantick_ui_model::script_editor::{Effect, Intent, Model, State as EditorState};
use quantick_ui_model::script_editor_host::{self as host, CompileResult, EditorHost};
use quantick_workspace::arrangement::Arrangement;
use quantick_workspace::layout_store::LayoutStore;

use super::{WindowChrome, WorkspaceOwners, layout_adapter};
use crate::indicator_ops as ops;
use crate::layout_adapter::LayoutChrome;
use crate::workspace_runtime::WorkspaceRuntime;

/// Persist `edit` through the layouts once its target is still live.
pub fn apply_indicator_edit<S: TabShell + 'static, C: LayoutChrome<S>>(
    runtime: &mut WorkspaceRuntime<S>,
    chrome: C,
    edit: IndicatorEdit,
) {
    if runtime.validate_target(edit.target()).is_ok() {
        layout_adapter(runtime, chrome).apply_indicator_edit(edit);
    }
}

/// Route a settings `change` to its worker, persisting the edit it makes.
pub fn apply_settings_change<S: TabShell + 'static, C: LayoutChrome<S>>(
    runtime: &mut WorkspaceRuntime<S>,
    chrome: C,
    change: Change,
) {
    if let Some(edit) = ops::apply_settings_change(runtime, change) {
        apply_indicator_edit(runtime, chrome, edit);
    }
}

/// The script editor's host: its state and validation, the library and
/// registry, the panes a saved script reloads.
pub struct ScriptEditorHost<'a, S: TabShell + 'static> {
    pub state: &'a mut EditorState,
    pub compilation: &'a mut Option<(u64, Receiver<CompileResult>)>,
    pub indicators: &'a mut IndicatorManager,
    pub tabs: &'a mut Arrangement<Tab<S>>,
    pub store: &'a mut LayoutStore,
}

impl<S: TabShell + 'static> EditorHost for ScriptEditorHost<'_, S> {
    fn update(&mut self, intent: Intent) -> Vec<Effect> {
        <Model as quantick_ui_model::Model>::update(self.state, intent)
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
    fn note_order(&mut self, id: &str) {
        ops::note_script_order(self.tabs, self.indicators, self.store, id);
    }
    fn publish(&mut self, document: &ScriptDocument) {
        ops::publish_script(self.tabs, self.indicators, self.store, document);
    }
    fn validate(&mut self, revision: u64, document: ScriptDocument) -> Result<(), ModelError> {
        *self.compilation = Some(ops::spawn_script_validator(revision, document)?);
        Ok(())
    }
}

impl<S: TabShell + 'static> ScriptEditorHost<'_, S> {
    /// One frame of the editor: `actions` in order, a finished check, then
    /// the idle work, timed from the editor's `epoch`. Answers the refusals.
    pub fn frame(
        &mut self,
        actions: Vec<ScriptEditorAction>,
        epoch: Instant,
        now: Instant,
    ) -> Vec<ModelError> {
        let refused = |action| host::apply(self, action).err();
        let refusals = actions.into_iter().filter_map(refused).collect();
        if let Some(intent) = host::completion(self.compilation) {
            host::settle(self, intent);
        }
        host::tick(self, epoch, now);
        refusals
    }
}

impl<S: TabShell + 'static, C> WorkspaceOwners<'_, S, C> {
    fn editor(&mut self) -> ScriptEditorHost<'_, S> {
        let runtime = &mut *self.runtime;
        ScriptEditorHost {
            state: &mut *self.script_editor,
            compilation: &mut *self.compilation,
            indicators: &mut runtime.indicators,
            tabs: &mut runtime.tabs,
            store: runtime.workspace.files.layouts_mut(),
        }
    }
}

impl<S: TabShell + 'static, C> IndicatorPickerPort for WorkspaceOwners<'_, S, C> {
    fn indicator_picker(&mut self, request: Request) -> (Picker, Vec<Entry>) {
        self.runtime.indicators.script_library.refresh_plugins();
        ops::indicator_picker(self.runtime, self.indicator_picker, request)
    }
}

impl<S: TabShell + 'static, C: LayoutChrome<S>> ScriptsPort for WorkspaceOwners<'_, S, C> {
    fn attach_script(&mut self, name: String, source: String, by_operator: bool) -> AttachedScript {
        let (edit, attached) = ops::attach_script(self.runtime, name, source, by_operator);
        apply_indicator_edit(self.runtime, &mut self.chrome, edit);
        attached
    }

    fn detach_operator_script(&mut self, slot: u64) -> Result<bool, IndicatorRefusal> {
        let Some(edit) = ops::detach_operator_script(self.runtime, slot)? else {
            return Ok(false);
        };
        apply_indicator_edit(self.runtime, &mut self.chrome, edit);
        Ok(true)
    }
}

impl<S: TabShell + 'static, C> ScriptEditorPort for WorkspaceOwners<'_, S, C>
where
    C: LayoutChrome<S> + WindowChrome<S>,
{
    fn set_script_numeric_input(
        &mut self,
        id: &str,
        name: &str,
        value: NumericValue,
    ) -> Result<(), IndicatorRefusal> {
        // A retired built-in's name addresses its twin's slot.
        let id = quantick_stores::script_library::twin_name(id);
        let editor = self.script_editor.editor();
        let settings_open = self.chrome.indicator_settings_open();
        let focused = ops::focused_editor_pane(self.runtime);
        let (target, values) = focused.numeric_input(editor, settings_open, id, name, &value)?;
        let change = Change::Inputs {
            target,
            values,
            commit: true,
        };
        apply_settings_change(self.runtime, &mut self.chrome, change);
        Ok(())
    }
    fn add_library_script(&mut self, id: &str) -> Result<(), IndicatorRefusal> {
        self.runtime.indicators.script_library.refresh_plugins();
        if let Some(index) = ops::library_script_to_add(self.runtime, id)?
            && let Some(edit) = ops::add_library_script_at(self.runtime, index)
        {
            apply_indicator_edit(self.runtime, &mut self.chrome, edit);
        }
        Ok(())
    }
    fn write_library_script(
        &mut self,
        id: &str,
        source: &str,
        replace: bool,
    ) -> Result<(), IndicatorRefusal> {
        ops::write_library_script(self.runtime, id, source, replace)?;
        host::settle(&mut self.editor(), Intent::Look(None));
        Ok(())
    }
    fn script_editor(
        &mut self,
        action: ScriptEditorAction,
    ) -> Result<Option<ScriptDocument>, IndicatorRefusal> {
        self.runtime.indicators.script_library.refresh_plugins();
        host::apply(&mut self.editor(), action)
            .map_err(|error| IndicatorRefusal::Rejected(error.to_string()))
    }
    fn script_library_state(&self, offset: usize, limit: usize) -> EditorResult {
        let (editor, library) = (
            self.script_editor.editor(),
            &self.runtime.indicators.script_library,
        );
        let focused = ops::focused_editor_pane(self.runtime);
        focused.inspect(editor, library.entries(), offset, limit)
    }
}

impl<S: TabShell + 'static, C> NativePort for WorkspaceOwners<'_, S, C>
where
    C: LayoutChrome<S> + WindowChrome<S>,
{
    fn saved(
        &mut self,
        target: &wire::Target,
    ) -> Result<Vec<(u64, SavedIndicator, bool)>, IndicatorRefusal> {
        self.layout().indicator_layout().native_saved(target)
    }
    fn settings_open(&self) -> bool {
        self.chrome.indicator_settings_open()
    }
    fn apply(
        &mut self,
        target: &wire::Target,
        slot: Option<u64>,
        edit: wire::Prepared,
    ) -> Result<u64, IndicatorRefusal> {
        (self.layout().indicator_layout()).native_apply(target, slot, edit)
    }
}

impl<S: TabShell + 'static, C: LayoutChrome<S>> IndicatorGuidePort for WorkspaceOwners<'_, S, C> {
    fn set_indicator_guide(
        &mut self,
        tab_id: u64,
        pane_id: u64,
        slot: u64,
        enabled: bool,
    ) -> Result<(), IndicatorRefusal> {
        let mut layout = self.layout();
        (layout.indicator_layout())
            .set_guide((tab_id, pane_id), SlotId(slot), enabled)
            .then_some(())
            .ok_or(IndicatorRefusal::NoLiveIndicator)
    }
}
