//! Reloading library scripts in their slots: at once with [`publish`] when
//! the app saves one, and about once a second for the files that changed on
//! disk since their slots last saw them.
//!
//! Contract: the host keeps the last poll instant and tells the time (`now`);
//! the registry records each changed file as seen before its read, so an
//! unreadable or oversized file is reported once, not every poll. The host
//! sends the returned sources to the owning panes' workers through
//! [`send_reload`], over the panes it lends as [`IndicatorPanes`].
use crate::indicator_layout::{IndicatorLayout, IndicatorPanes, saved_inputs};
use crate::indicator_manager::IndicatorManager;
use quantick_chart::indicator_registry::{IndicatorRegistry, TabSlot};
use quantick_chart::indicator_session::{IndicatorCommand, IndicatorSource};
use quantick_indicators::javascript::JsScript;
use quantick_indicators::script_runtime::{ScriptRuntime, is_javascript};
use quantick_indicators::{InputSpec, InputValue, bind_by_name};
use quantick_stores::indicator_state::{SavedInput, SavedInputExt as _};
use quantick_stores::script_library::{ScriptDocument, ScriptLibrary};
use quantick_workspace::layout_store::LayoutStore;
use std::time::{Duration, Instant};

#[cfg(test)]
#[path = "script_reload_tests.rs"]
mod script_reload_tests;

/// How often the script files' modification times are read.
pub const SCRIPT_RELOAD_POLL_INTERVAL: Duration = Duration::from_millis(1_000);

/// The watched scripts whose file changed: owner, file name and new text.
pub fn changed_scripts(
    registry: &mut IndicatorRegistry,
    library: &ScriptLibrary,
    last_poll: &mut Instant,
    now: Instant,
) -> Vec<(TabSlot, String, String)> {
    if registry.script_files().is_empty()
        || now.saturating_duration_since(*last_poll) < SCRIPT_RELOAD_POLL_INTERVAL
    {
        return Vec::new();
    }
    *last_poll = now;
    let mut reloads = Vec::new();
    for watch in 0..registry.script_files().len() {
        let (owner, index, seen_mtime) = registry.script_files()[watch];
        let Some((path, mtime)) = library.file_info(index) else {
            continue;
        };
        if mtime == seen_mtime {
            continue;
        }
        registry.observe_script(owner, mtime);
        // The library's read, so the size cap a first load meets holds on reload.
        let Some(read) = library.read(index) else {
            continue;
        };
        match read {
            Ok(text) => {
                let name = path
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_else(|| path.display().to_string());
                reloads.push((owner, name, text));
            }
            Err(error) => tracing::warn!(
                target: "quantick::app",
                schema_version = 1_u8,
                event_code = "INDICATOR_SCRIPT_UNREADABLE",
                script = %path.display(),
                error = %error,
                action = "reload_skipped",
                "cannot re-read a changed indicator script"
            ),
        }
    }
    reloads
}

/// Log one changed script's reload into its slot.
pub fn log_reload(owner: TabSlot, name: &str) {
    tracing::info!(target: "quantick::app", schema_version = 1_u8,
        event_code = "INDICATOR_SCRIPT_RELOAD", script = %name, tab = owner.tab,
        pane = ?owner.side, action = "recompile_and_replay", "indicator script changed on disk");
}

/// Send `owner`'s pane worker `source` with the slot's `saved` inputs;
/// whether the pane is still there.
pub fn send_reload(
    panes: &mut impl IndicatorPanes,
    owner: TabSlot,
    source: IndicatorSource,
    saved: Option<Vec<InputValue>>,
) -> bool {
    let at = (owner.tab, owner.side);
    let here = owner.workspace == panes.workspace()
        && panes.pane(at).is_some_and(|pane| pane.id == owner.pane);
    if here {
        panes.send(at, IndicatorCommand::reload(owner.slot, source, saved));
    }
    here
}

/// Whether saving `document` from the app reloads it at once: JavaScript only,
/// the watcher reloads any other.
pub fn reloads_on_save(document: &ScriptDocument) -> bool {
    is_javascript(&document.id)
}

/// Before a save replaces the file of script `name`: note what order its
/// saved values are in when no view says it, read off the file they were
/// saved for. A file that does not load leaves the order unknown.
pub fn note_order(
    layout: &mut IndicatorLayout<'_, impl IndicatorPanes>,
    name: &str,
    runtime: &'static dyn ScriptRuntime,
) {
    layout.orders.forget_unless_running(layout.registry, name);
    if !is_javascript(name) || layout.saved_order(name).is_some() {
        return;
    }
    let replaced = layout.library.index_of(name);
    let source = replaced.and_then(|index| layout.library.read(index)?.ok());
    let script = source.and_then(|source| JsScript::load(runtime, &source).ok());
    if let Some(script) = script {
        let declared = script.declaration().inputs.clone();
        layout.orders.remember(name, declared);
    }
}

/// Reload every slot running `document` with its new source, each keeping the
/// inputs the trader set. A JavaScript script's values follow their input's
/// name, on the layouts that save them too; any other binds by position.
pub fn publish(
    layout: &mut IndicatorLayout<'_, impl IndicatorPanes>,
    document: &ScriptDocument,
    runtime: &'static dyn ScriptRuntime,
) {
    let owners: Vec<TabSlot> = layout.registry.script_slots(&document.id).collect();
    let declared = is_javascript(&document.id)
        .then(|| JsScript::load(runtime, &document.source).ok())
        .flatten()
        .map(|script| script.declaration().inputs.clone());
    if let Some(declared) = &declared {
        order_saved_inputs(layout, &document.id, declared);
    }
    for owner in owners {
        let saved = saved_inputs(&layout.panes, layout.registry, layout.store, owner);
        // Off the layout, such as an operator's overlay: what it runs with.
        let saved = saved.or_else(|| {
            let view = (layout.view_at(owner)).filter(|view| !view.input_values.is_empty())?;
            let values: Vec<_> = view.input_values.iter().cloned().map(Some).collect();
            let declared = declared.as_deref()?;
            Some(bind_by_name(&view.descriptor.inputs, &values, declared).values)
        });
        let source = IndicatorSource::Script {
            name: document.id.clone(),
            text: document.source.clone(),
        };
        send_reload(&mut layout.panes, owner, source, saved);
    }
}

/// Put the values every layout saves for script `name` in the order of
/// `declared`, matched by input name, so a reload, a chart opened later and a
/// restart all bind them to the inputs the trader set.
fn order_saved_inputs(
    layout: &mut IndicatorLayout<'_, impl IndicatorPanes>,
    name: &str,
    declared: &[InputSpec],
) {
    // A view still shows the version before the last reload until its worker
    // answers, and for good when that reload failed there, so the order the
    // last reload wrote comes first.
    let Some(ordered) = layout.saved_order(name) else {
        return;
    };
    let mut changed = false;
    for entry in layout.store.session_mut().script_entries_mut(name) {
        if entry.inputs.is_empty() {
            continue;
        }
        let saved: Vec<_> = entry.inputs.iter().map(SavedInput::to_value).collect();
        let bound = bind_by_name(&ordered, &saved, declared).values;
        let inputs: Vec<_> = bound.iter().map(SavedInput::from_value).collect();
        changed |= entry.inputs != inputs;
        entry.inputs = inputs;
    }
    if changed {
        layout.store.mark_changed(layout.now);
    }
    layout.orders.remember(name, declared.to_vec());
}

/// Reload every slot whose script file changed on disk since the last poll.
pub fn reload_changed(
    manager: &mut IndicatorManager,
    panes: &mut impl IndicatorPanes,
    store: &LayoutStore,
    now: Instant,
) {
    for (owner, name, text) in manager.poll_script_files(now) {
        let source = IndicatorSource::Script {
            name: name.clone(),
            text,
        };
        // An edit made outside binds the saved values by position.
        manager.input_orders.forget(&name);
        let saved = saved_inputs(&*panes, &manager.registry, store, owner);
        if send_reload(panes, owner, source, saved) {
            log_reload(owner, &name);
        }
    }
}
