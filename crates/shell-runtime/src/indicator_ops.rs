//! Headless indicator and script-editor runtime operations over
//! [`WorkspaceRuntime`].
use std::sync::mpsc::Receiver;

use quantick_chart::indicator_registry::TabSlot;
use quantick_chart::indicator_session::SlotId;
use quantick_chart::indicator_views::legend::LegendAction;
use quantick_chart_interaction::pane::PaneSide;
use quantick_control_handlers::indicator_host::AttachedScript;
use quantick_control_wire::command::Invoke;
use quantick_control_wire::indicator_host::IndicatorRefusal;
use quantick_control_wire::native_indicator::{self as native, SlotOp};
use quantick_control_wire::script;
use quantick_session::tab::Tab;
use quantick_session::tab_shell::TabShell;
use quantick_stores::indicator_picker::{Entry, Picker, Request};
use quantick_stores::script_library::{ScriptDocument, ScriptLibraryPort};
use quantick_ui_model::chrome_toolbar::Action as ToolbarAction;
use quantick_ui_model::error::ModelError;
use quantick_ui_model::indicator_layout::{IndicatorEdit, IndicatorLayout};
use quantick_ui_model::indicator_manager::{IndicatorManager, LegendOutcome};
use quantick_ui_model::indicator_picker::{Model as PickerModel, State as PickerState};
use quantick_ui_model::indicator_settings::Change;
use quantick_ui_model::script_editor_host::{self as editor_host, CompileResult, FocusedPane};
use quantick_ui_model::script_reload;
use quantick_ui_model::tab_layout::Tabs;
use quantick_workspace::arrangement::Arrangement;
use quantick_workspace::layout_store::LayoutStore;

use crate::workspace_runtime::WorkspaceRuntime;

/// Attach library script `index` to the active tab's focused pane, watching its
/// file for edits, and return any layout edit that must be persisted.
pub fn add_library_script_at<S: TabShell>(
    runtime: &mut WorkspaceRuntime<S>,
    index: usize,
) -> Option<IndicatorEdit> {
    runtime.active_tab_mut().focused_pane_mut().legend_collapsed = false;
    let target = (
        runtime.tabs.active_id(),
        runtime.active_tab().focused_side(),
    );
    let tabs = &mut runtime.tabs;
    let pane = tabs.runtime_mut(tabs.active_index()).pane_mut(target.1);
    let (_, added) = runtime.indicators.add_library(&mut **pane, target, index)?;
    runtime.indicators.watch_attachment(added.watch);
    added.attachment.map(IndicatorEdit::Attached)
}

/// The call an agent reaches for an act by hand, or the layout edit no call
/// expresses, applied by its owner: a hide on a slot that is not saved or not
/// loaded, a removal of one neither saved nor an operator's overlay, a script
/// the picker added.
type CallOrEdit = Result<Invoke, IndicatorEdit>;

/// What toolbar indicator act `action` runs, on the active tab's focused
/// pane; `None` when nothing is left to run. A hide flips what the pane shows
/// now; a script add attaches here, and its edit saves the layout.
pub fn toolbar_act<S: TabShell>(
    runtime: &mut WorkspaceRuntime<S>,
    action: &ToolbarAction,
) -> Option<CallOrEdit> {
    let at = (
        runtime.tabs.active_id(),
        runtime.active_tab().focused_side(),
    );
    let slot = SlotId;
    match *action {
        ToolbarAction::AddNative(id) => {
            let pane_id = runtime.active_tab().focused_pane().id;
            Some(Ok(native::add(at.0, pane_id, id)))
        }
        ToolbarAction::ToggleIndicatorHidden(s) => {
            pane_act(runtime, at, LegendAction::ToggleHidden(slot(s)))
        }
        ToolbarAction::RemoveIndicator(s) => pane_act(runtime, at, LegendAction::Remove(slot(s))),
        ToolbarAction::AddScriptIndicator(i) => add_library_script_at(runtime, i).map(Err),
        _ => None,
    }
}

/// What a legend row's eye or close, or the pane menu's hide row, runs on
/// pane `side` of `tab`: the call an agent reaches for the same act, or the
/// layout edit no call expresses. `None` for any other legend action.
pub fn pane_act<S: TabShell>(
    runtime: &mut WorkspaceRuntime<S>,
    (tab, side): (u64, PaneSide),
    action: LegendAction,
) -> Option<CallOrEdit> {
    let pane = runtime.tabs.by_id(tab)?.pane(side);
    let pane_id = pane.id;
    let registry = &runtime.indicators.registry;
    let saved = |slot: u64| registry.layout_slots_at(tab, side).contains(&SlotId(slot));
    let call = match action {
        LegendAction::ToggleHidden(SlotId(slot)) => {
            let view = pane
                .indicators
                .all()
                .iter()
                .find(|view| view.slot.0 == slot);
            match view {
                Some(view) if saved(slot) && view.error.is_none() => {
                    let op = SlotOp::SetHidden {
                        hidden: !view.hidden,
                    };
                    native::set_slot(tab, pane_id, slot, op)
                }
                _ => {
                    let LegendOutcome::Edit(edit) = apply_legend_action(runtime, tab, side, action)
                    else {
                        return None;
                    };
                    return Some(Err(edit));
                }
            }
        }
        LegendAction::Remove(SlotId(slot)) => {
            let target = TabSlot {
                workspace: runtime.id(),
                pane: pane_id,
                tab,
                side,
                slot: SlotId(slot),
            };
            let operator = registry.operator_target(slot);
            if saved(slot) {
                native::set_slot(tab, pane_id, slot, SlotOp::Remove {})
            } else if matches!(operator, Ok(Some(owner)) if owner == target) {
                script::detach(slot)
            } else {
                return Some(Err(IndicatorEdit::Remove(target)));
            }
        }
        _ => return None,
    };
    Some(Ok(call))
}

/// What a legend action on pane `side` of `tab` does: the outcome the
/// window settles, and the call an eye or a close runs as the trader's hand,
/// in place of the layout edit it would otherwise make directly.
pub fn legend_step<S: TabShell>(
    runtime: &mut WorkspaceRuntime<S>,
    at: (u64, PaneSide),
    action: LegendAction,
) -> (LegendOutcome, Option<Invoke>) {
    match pane_act(runtime, at, action) {
        Some(Ok(call)) => (LegendOutcome::None, Some(call)),
        Some(Err(edit)) => (LegendOutcome::Edit(edit), None),
        None => (apply_legend_action(runtime, at.0, at.1, action), None),
    }
}

/// Validate `change`'s target, forward any worker command, and return any
/// layout edit to persist.
pub fn apply_settings_change<S: TabShell>(
    runtime: &WorkspaceRuntime<S>,
    change: Change,
) -> Option<IndicatorEdit> {
    if runtime.validate_target(change.target()).is_err() {
        return None;
    }
    let target = change.target();
    let pane = (runtime.tabs.by_id(target.tab)).map(|tab| tab.pane(target.side));
    let view = pane.and_then(|pane| pane.indicators.all().iter().find(|v| v.slot == target.slot));
    let declared = view.map_or(&[][..], |view| &view.descriptor.inputs);
    let (edit, command) = change.route(declared);
    if let (Some(pane), Some(command)) = (pane, command) {
        pane.indicator_worker.send(command);
    }
    edit
}

/// Apply one indicator legend action on `(tab_id, side)`.
pub fn apply_legend_action<S: TabShell>(
    runtime: &mut WorkspaceRuntime<S>,
    tab_id: u64,
    side: PaneSide,
    action: LegendAction,
) -> LegendOutcome {
    let Some(tab) = runtime.tabs.by_id_mut(tab_id) else {
        return LegendOutcome::None;
    };
    let pane = tab.pane_mut(side);
    let pane_id = pane.id;
    let core = &mut **pane;
    let views = &mut core.indicators;
    let collapsed = &mut core.legend_collapsed;
    runtime
        .indicators
        .legend(action, views, collapsed, (tab_id, side), pane_id)
}

/// Serve one indicator-picker control request against the focused pane.
pub fn indicator_picker<S: TabShell>(
    runtime: &WorkspaceRuntime<S>,
    picker: &mut PickerState,
    request: Request,
) -> (Picker, Vec<Entry>) {
    let target = (
        runtime.tabs.active_id(),
        runtime.active_tab().focused_pane().id,
    );
    PickerModel::control(
        picker,
        target,
        runtime.indicators.script_library.entries(),
        request,
    )
}

/// Attach a script to the active tab's focused pane and return the resulting
/// layout edit and wire descriptor.
pub fn attach_script<S: TabShell>(
    runtime: &mut WorkspaceRuntime<S>,
    name: String,
    source: String,
    by_operator: bool,
) -> (IndicatorEdit, AttachedScript) {
    let active = runtime.tabs.active_index();
    let target = (
        runtime.tabs.active_id(),
        runtime.tabs[active].focused_side(),
    );
    let pane = runtime.tabs.runtime_mut(active).pane_mut(target.1);
    let registry = &mut runtime.indicators.registry;
    let attached = registry.attach_script(&mut **pane, target, name, source, by_operator);
    let owner = attached.target;
    (
        IndicatorEdit::Attached(attached),
        AttachedScript {
            tab_id: owner.tab,
            pane_side: quantick_control_handlers::pane_side_dto(owner.side),
            slot: owner.slot.0,
        },
    )
}

/// Resolve an operator-attached script slot for removal, refusing trader-owned
/// slots.
pub fn detach_operator_script<S: TabShell>(
    runtime: &WorkspaceRuntime<S>,
    slot: u64,
) -> Result<Option<IndicatorEdit>, IndicatorRefusal> {
    let operator = runtime.indicators.registry.operator_target(slot);
    let Some(target) = operator.map_err(|_| IndicatorRefusal::TradersOwn)? else {
        return Ok(None);
    };
    runtime
        .validate_target(target)
        .map_err(|_| IndicatorRefusal::TradersOwn)?;
    Ok(Some(IndicatorEdit::Remove(target)))
}

/// The active tab's focused pane, as the script editor reads it.
pub fn focused_editor_pane<S: TabShell>(
    runtime: &WorkspaceRuntime<S>,
) -> FocusedPane<'_, Tabs<&Arrangement<Tab<S>>>> {
    let tabs = &runtime.tabs;
    let at = (tabs.active_id(), tabs[tabs.active_index()].focused_side());
    FocusedPane {
        panes: Tabs(tabs),
        registry: &runtime.indicators.registry,
        store: runtime.workspace.files.layouts(),
        orders: &runtime.indicators.input_orders,
        at,
    }
}

/// Validate a script library id and return its library index if it is not
/// already attached to the focused pane.
pub fn library_script_to_add<S: TabShell + 'static>(
    runtime: &WorkspaceRuntime<S>,
    id: &str,
) -> Result<Option<usize>, IndicatorRefusal> {
    ScriptLibraryPort::read(&runtime.indicators.script_library, id)
        .map_err(|error| IndicatorRefusal::Rejected(error.to_string()))?;
    let index = runtime
        .indicators
        .script_library
        .index_of(id)
        .ok_or(IndicatorRefusal::UnknownLibraryScript)?;
    // A retired built-in's name finds the slot its twin holds.
    let name = &runtime.indicators.script_library.entries()[index].name;
    Ok(focused_editor_pane(runtime)
        .attached(name)
        .is_none()
        .then_some(index))
}

/// Write `source` as library file `id`. It then reloads at once in every
/// slot running it, the file's new time marked seen so the watcher does not
/// reload it again.
///
/// # Errors
///
/// The library refuses the name or the write; nothing reloads then.
pub fn write_library_script<S: TabShell + 'static>(
    runtime: &mut WorkspaceRuntime<S>,
    id: &str,
    source: &str,
    replace: bool,
) -> Result<(), IndicatorRefusal> {
    let store = runtime.workspace.files.layouts_mut();
    let indicators = &mut runtime.indicators;
    note_script_order(&mut runtime.tabs, indicators, store, id);
    let document = (indicators.script_library)
        .write(id, source, replace)
        .map_err(|error| IndicatorRefusal::Rejected(error.to_string()))?;
    let library = &indicators.script_library;
    editor_host::observe_saved(library, &mut indicators.registry, &document);
    publish_script(&mut runtime.tabs, indicators, store, &document);
    Ok(())
}

/// Before a save replaces the file of script `id`, note what order its saved
/// input values are in.
pub(crate) fn note_script_order<S: TabShell + 'static>(
    tabs: &mut Arrangement<Tab<S>>,
    indicators: &mut IndicatorManager,
    store: &mut LayoutStore,
    id: &str,
) {
    let mut layout = script_layout(tabs, indicators, store);
    script_reload::note_order(&mut layout, id, crate::scripts::script_runtime());
}

/// Reload every slot running `document`: what a saved file and a validated
/// editor source both do.
pub(crate) fn publish_script<S: TabShell + 'static>(
    tabs: &mut Arrangement<Tab<S>>,
    indicators: &mut IndicatorManager,
    store: &mut LayoutStore,
    document: &ScriptDocument,
) {
    let mut layout = script_layout(tabs, indicators, store);
    script_reload::publish(&mut layout, document, crate::scripts::script_runtime());
}

/// The panes lent with the indicator state a script's reload changes.
fn script_layout<'a, S: TabShell + 'static>(
    tabs: &'a mut Arrangement<Tab<S>>,
    indicators: &'a mut IndicatorManager,
    store: &'a mut LayoutStore,
) -> IndicatorLayout<'a, Tabs<&'a mut Arrangement<Tab<S>>>> {
    IndicatorLayout {
        panes: Tabs(tabs),
        registry: &mut indicators.registry,
        store,
        library: &indicators.script_library,
        orders: &mut indicators.input_orders,
        now: crate::metrics::instant_now(),
    }
}

/// Spawn a detached background script validation worker for `document`.
pub fn spawn_script_validator(
    revision: u64,
    document: ScriptDocument,
) -> Result<(u64, Receiver<CompileResult>), ModelError> {
    let (sender, receiver) = std::sync::mpsc::sync_channel(1);
    crate::threads::spawn_detached("quantick-script-validator", move || {
        let _ = sender.send(editor_host::validation(
            revision,
            document,
            crate::scripts::script_runtime(),
        ));
    })
    .map_err(|error| ModelError::host(format!("cannot validate source: {error}")))?;
    Ok((revision, receiver))
}
