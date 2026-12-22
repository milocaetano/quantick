use crate::indicator_host::{
    AttachedScript, IndicatorGuidePort, IndicatorPickerPort, NativePort, ScriptEditorPort,
    ScriptsPort,
};
use quantick_chart::indicator_session::{IndicatorEvent, SlotId};
use quantick_control::annotation::PaneSideDto;
use quantick_control_wire::indicator_host::IndicatorRefusal;
use quantick_control_wire::native_indicator as wire;
use quantick_control_wire::script_editor::{
    EditorResult, NumericValue, ScriptDocument, ScriptEditorAction,
};
use quantick_indicators::IndicatorDescriptor;
use quantick_stores::indicator_picker::{Entry, Picker, Request};
use quantick_stores::indicator_state::SavedIndicator;

/// A fake indicator owner: what each indicator and script call reached it
/// with, and the refusal it answers when a test sets one.
#[derive(Default)]
pub struct FakeIndicators {
    /// Every script attached: name, source, attached by an operator.
    pub attached: Vec<(String, String, bool)>,
    /// Every guide set: tab, pane, slot, on.
    pub guides: Vec<(u64, u64, u64, bool)>,
    /// Every library script added to the chart.
    pub added: Vec<String>,
    /// Every editor action run.
    pub actions: Vec<ScriptEditorAction>,
    /// Every library file written: name, source, replace.
    pub written: Vec<(String, String, bool)>,
    /// Every native edit applied: slot, edit.
    pub applied: Vec<(Option<u64>, wire::Prepared)>,
    /// The saved native indicators every target reads.
    pub saved: Vec<(u64, SavedIndicator, bool)>,
    /// Whether the indicator settings dialog is open.
    pub settings_open: bool,
    /// The picker every request reaches, on tab 1's pane 0.
    pub picker: Picker,
    /// What the guide, editor and `saved` calls answer instead of
    /// succeeding; attach, detach and `apply` keep their own rules.
    pub refusal: Option<IndicatorRefusal>,
}

impl FakeIndicators {
    fn refused(&self) -> Result<(), IndicatorRefusal> {
        self.refusal.clone().map_or(Ok(()), Err)
    }
}

impl IndicatorPickerPort for &mut FakeIndicators {
    fn indicator_picker(&mut self, request: Request) -> (Picker, Vec<Entry>) {
        self.picker.apply((1, 0), request);
        (self.picker.clone(), Vec::new())
    }
}

impl ScriptsPort for &mut FakeIndicators {
    fn attach_script(&mut self, name: String, source: String, by_operator: bool) -> AttachedScript {
        self.attached.push((name, source, by_operator));
        AttachedScript {
            tab_id: 1,
            pane_side: PaneSideDto::Flow,
            slot: self.attached.len() as u64 - 1,
        }
    }
    fn detach_operator_script(&mut self, slot: u64) -> Result<bool, IndicatorRefusal> {
        let Some((_, _, by_operator)) = self.attached.get(slot as usize) else {
            return Ok(false);
        };
        if *by_operator {
            Ok(true)
        } else {
            Err(IndicatorRefusal::TradersOwn)
        }
    }
}

impl IndicatorGuidePort for &mut FakeIndicators {
    fn set_indicator_guide(
        &mut self,
        tab_id: u64,
        pane_id: u64,
        slot: u64,
        enabled: bool,
    ) -> Result<(), IndicatorRefusal> {
        self.refused()?;
        self.guides.push((tab_id, pane_id, slot, enabled));
        Ok(())
    }
}

impl ScriptEditorPort for &mut FakeIndicators {
    fn set_script_numeric_input(
        &mut self,
        _id: &str,
        _name: &str,
        _value: NumericValue,
    ) -> Result<(), IndicatorRefusal> {
        self.refused()
    }
    fn add_library_script(&mut self, id: &str) -> Result<(), IndicatorRefusal> {
        self.refused()?;
        self.added.push(id.to_owned());
        Ok(())
    }
    fn write_library_script(
        &mut self,
        id: &str,
        source: &str,
        replace: bool,
    ) -> Result<(), IndicatorRefusal> {
        self.refused()?;
        self.written
            .push((id.to_owned(), source.to_owned(), replace));
        Ok(())
    }
    fn script_editor(
        &mut self,
        action: ScriptEditorAction,
    ) -> Result<Option<ScriptDocument>, IndicatorRefusal> {
        self.refused()?;
        self.actions.push(action);
        Ok(None)
    }
    fn script_library_state(&self, _offset: usize, _limit: usize) -> EditorResult {
        EditorResult::default()
    }
}

impl NativePort for &mut FakeIndicators {
    fn saved(
        &mut self,
        _target: &wire::Target,
    ) -> Result<Vec<(u64, SavedIndicator, bool)>, IndicatorRefusal> {
        self.refused()?;
        Ok(self.saved.clone())
    }
    fn settings_open(&self) -> bool {
        self.settings_open
    }
    fn apply(
        &mut self,
        _target: &wire::Target,
        slot: Option<u64>,
        edit: wire::Prepared,
    ) -> Result<u64, IndicatorRefusal> {
        self.applied.push((slot, edit));
        Ok(slot.unwrap_or(7))
    }
}

/// The rebuild a worker sends for `slot`, as a test shapes it: no paint, no
/// bound inputs, not stale, and the row count taken from the columns, which
/// is exact for every test that declares its plots.
pub(crate) fn rebuilt(
    slot: SlotId,
    descriptor: IndicatorDescriptor,
    columns: Vec<Vec<f64>>,
) -> IndicatorEvent {
    IndicatorEvent::Rebuilt {
        slot,
        descriptor,
        rows: columns.first().map_or(0, Vec::len),
        columns,
        bar_paint: Vec::new(),
        inputs: Vec::new(),
        stale: None,
    }
}
