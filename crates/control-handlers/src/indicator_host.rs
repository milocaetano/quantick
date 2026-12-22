//! The indicator and script families' one port: the window lends the owner
//! of the bound workspace's indicators, and that owner serves every call —
//! the picker, the scripts, the source editor, native indicators and the
//! per-indicator guide.
use quantick_control::annotation::PaneSideDto;

use crate::lend::Family;
use quantick_control_wire::indicator_host::IndicatorRefusal;
use quantick_control_wire::native_indicator as wire;
use quantick_control_wire::script_editor::{
    EditorResult, NumericValue, ScriptDocument, ScriptEditorAction,
};
use quantick_stores::indicator_picker::{Entry, Picker, Request};
use quantick_stores::indicator_state::SavedIndicator;

/// The indicator family: every call borrows the owner of the bound
/// workspace's indicators, the window's [`IndicatorOwner`].
pub struct Indicators;

impl Family for Indicators {
    type Lent<'a> = Box<dyn IndicatorOwner + 'a>;
}

/// Lent calls that are themselves the owner convert as they are.
impl<'a, T: IndicatorOwner + 'a> From<T> for Box<dyn IndicatorOwner + 'a> {
    fn from(owner: T) -> Self {
        Box::new(owner)
    }
}

/// Every port the indicator owner serves, as one object the window lends.
pub trait IndicatorOwner:
    IndicatorPickerPort + ScriptsPort + ScriptEditorPort + NativePort + IndicatorGuidePort
{
}

impl<T> IndicatorOwner for T where
    T: IndicatorPickerPort
        + ScriptsPort
        + ScriptEditorPort
        + NativePort
        + IndicatorGuidePort
        + ?Sized
{
}

/// The searchable indicator dialog's shared state.
pub trait IndicatorPickerPort {
    /// Apply a validated request on the focused pane of the tab on screen;
    /// answers the sitting it leaves and every entry matching it.
    fn indicator_picker(&mut self, request: Request) -> (Picker, Vec<Entry>);
}

/// Indicator scripts an operator attaches and detaches.
pub trait ScriptsPort {
    /// Attach compiled `source` to the focused pane of the tab on screen, as
    /// an operator's or the trader's own; answers where it landed.
    fn attach_script(&mut self, name: String, source: String, by_operator: bool) -> AttachedScript;
    /// Detach an operator-attached slot; `Ok(false)` when there was nothing
    /// to detach.
    ///
    /// # Errors
    ///
    /// [`IndicatorRefusal::TradersOwn`] when the slot is the trader's own.
    fn detach_operator_script(&mut self, slot: u64) -> Result<bool, IndicatorRefusal>;
}

/// The per-indicator price-hover guide, shared by the pane menu and control.
pub trait IndicatorGuidePort {
    /// Switch the guide of `slot` on the pane `tab_id` and `pane_id` name.
    ///
    /// # Errors
    ///
    /// [`IndicatorRefusal::NoLiveIndicator`] when the target names no live
    /// non-price indicator.
    fn set_indicator_guide(
        &mut self,
        tab_id: u64,
        pane_id: u64,
        slot: u64,
        enabled: bool,
    ) -> Result<(), IndicatorRefusal>;
}

/// Native indicators on a pane, as their edit and list read them.
pub trait NativePort {
    /// The saved indicators on `target`'s pane: slot, entry, and whether
    /// its view is live.
    ///
    /// # Errors
    ///
    /// The target names no open pane.
    fn saved(
        &mut self,
        target: &wire::Target,
    ) -> Result<Vec<(u64, SavedIndicator, bool)>, IndicatorRefusal>;
    fn settings_open(&self) -> bool;
    /// Apply a prepared edit; answers the slot it landed on.
    ///
    /// # Errors
    ///
    /// The target, its slot or its view is gone.
    fn apply(
        &mut self,
        target: &wire::Target,
        slot: Option<u64>,
        edit: wire::Prepared,
    ) -> Result<u64, IndicatorRefusal>;
}

/// The script library and its editor, as the editor call drives them.
pub trait ScriptEditorPort {
    /// Set one numeric input of the open, attached script.
    ///
    /// # Errors
    ///
    /// Why the input cannot be edited now.
    fn set_script_numeric_input(
        &mut self,
        id: &str,
        name: &str,
        value: NumericValue,
    ) -> Result<(), IndicatorRefusal>;
    /// Attach library script `id` to the focused pane, once.
    ///
    /// # Errors
    ///
    /// The library holds no such script.
    fn add_library_script(&mut self, id: &str) -> Result<(), IndicatorRefusal>;
    /// Write `source` as library file `id`: new, or with `replace` over one
    /// of the folder's own files; the attached copies reload.
    ///
    /// # Errors
    ///
    /// The library refuses the name or the write.
    fn write_library_script(
        &mut self,
        id: &str,
        source: &str,
        replace: bool,
    ) -> Result<(), IndicatorRefusal>;
    /// Run one editor action; answers the document it leaves open.
    ///
    /// # Errors
    ///
    /// The editor refuses the action.
    fn script_editor(
        &mut self,
        action: ScriptEditorAction,
    ) -> Result<Option<ScriptDocument>, IndicatorRefusal>;
    /// The editor and one page of the library.
    fn script_library_state(&self, offset: usize, limit: usize) -> EditorResult;
}

/// Where an attached script landed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AttachedScript {
    pub tab_id: u64,
    pub pane_side: PaneSideDto,
    pub slot: u64,
}
