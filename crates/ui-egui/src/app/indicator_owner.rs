//! The indicator owner's control ports: the bound workspace's indicators,
//! the picker, the script library and its editor, served by the split-borrow
//! adapter the window lends ([`IndicatorControlHost`]).
//!
//! [`IndicatorControlHost`]: quantick_control_handlers::indicator_host::IndicatorControlHost
use super::indicator_wiring::IndicatorWiring;
use super::script_editor_wiring;
use quantick_chart::indicator_session::SlotId;
use quantick_control_handlers::indicator_host::{
    AttachedScript, IndicatorGuidePort, IndicatorPickerPort, NativePort, ScriptEditorPort,
    ScriptsPort,
};
use quantick_control_wire::indicator_host::IndicatorRefusal;
use quantick_control_wire::native_indicator as wire;
use quantick_control_wire::script_editor::{EditorResult, NumericValue};
use quantick_shell_runtime::indicator_ops as ops;
use quantick_stores::indicator_picker::{Entry, Picker, Request};
use quantick_stores::indicator_state::SavedIndicator;
use quantick_stores::script_library::{ScriptDocument, ScriptEditorAction};

impl IndicatorPickerPort for IndicatorWiring<'_> {
    fn indicator_picker(&mut self, request: Request) -> (Picker, Vec<Entry>) {
        ops::indicator_picker(
            self.runtime,
            &mut self.surfaces.indicator_picker.model_state,
            request,
        )
    }
}

impl ScriptsPort for IndicatorWiring<'_> {
    fn attach_script(&mut self, name: String, source: String, by_operator: bool) -> AttachedScript {
        let (edit, attached) = ops::attach_script(self.runtime, name, source, by_operator);
        self.apply_indicator_edit(edit);
        attached
    }

    fn detach_operator_script(&mut self, slot: u64) -> Result<bool, IndicatorRefusal> {
        let Some(edit) = ops::detach_operator_script(self.runtime, slot)? else {
            return Ok(false);
        };
        self.apply_indicator_edit(edit);
        Ok(true)
    }
}

impl ScriptEditorPort for IndicatorWiring<'_> {
    fn set_script_numeric_input(
        &mut self,
        id: &str,
        name: &str,
        value: NumericValue,
    ) -> Result<(), IndicatorRefusal> {
        script_editor_wiring::set_numeric_input(self, id, name, value)
    }
    fn add_library_script(&mut self, id: &str) -> Result<(), IndicatorRefusal> {
        script_editor_wiring::add_to_chart(self, id)
    }
    fn script_editor(
        &mut self,
        action: ScriptEditorAction,
    ) -> Result<Option<ScriptDocument>, IndicatorRefusal> {
        quantick_ui_model::script_editor_host::apply(&mut self.editor(), action)
            .map_err(|error| IndicatorRefusal::Rejected(error.to_string()))
    }
    fn script_library_state(&self, offset: usize, limit: usize) -> EditorResult {
        let editor = self.surfaces.script_editor.model_state.editor();
        let (focused, library) = (
            script_editor_wiring::focused(self.runtime),
            &self.runtime.indicators.script_library,
        );
        focused.inspect(editor, library.entries(), offset, limit)
    }
}

impl NativePort for IndicatorWiring<'_> {
    fn saved(
        &mut self,
        target: &wire::Target,
    ) -> Result<Vec<(u64, SavedIndicator, bool)>, IndicatorRefusal> {
        self.layout().indicator_layout().native_saved(target)
    }
    fn settings_open(&self) -> bool {
        self.surfaces
            .indicator_settings
            .model_state
            .dialog()
            .is_some()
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

impl IndicatorGuidePort for IndicatorWiring<'_> {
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
