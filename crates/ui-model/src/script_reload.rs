//! Reloading library scripts in their slots: at once with [`publish`] when
//! the app saves one, and about once a second for the files that changed on
//! disk since their slots last saw them.
//!
//! Contract: the host keeps the last poll instant and tells the time (`now`);
//! the registry records each changed file as seen before its read, so an
//! unreadable or oversized file is reported once, not every poll. The host
//! sends the returned sources to the owning panes' workers through
//! [`send_reload`], over the panes it lends as [`IndicatorPanes`].
//!
//! The same poll carries out what the workers said about the files they ran:
//! the last version of a script that worked is kept for the next start.
use crate::indicator_layout::{IndicatorLayout, IndicatorPanes, saved_inputs};
use crate::indicator_manager::IndicatorManager;
use quantick_chart::indicator_registry::{IndicatorRegistry, TabSlot};
use quantick_chart::indicator_session::{FileCheck, IndicatorCommand, IndicatorSource};
use quantick_chart::indicator_views::IndicatorViews;
use quantick_indicators::javascript::JsScript;
use quantick_indicators::script_runtime::{ScriptRuntime, is_javascript};
use quantick_indicators::{InputSpec, InputValue, bind_by_name};
use quantick_stores::StoreError;
use quantick_stores::indicator_state::{SavedInput, SavedInputExt as _};
use quantick_stores::script_library::{ScriptDocument, ScriptLibrary};
use quantick_workspace::layout_store::LayoutStore;
use std::collections::BTreeSet;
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

/// Before a save replaces the file of script `name`: note what order its
/// saved values are in when no view says it, read off the file they were
/// saved for. A file that does not load leaves the order last remembered.
pub fn note_order(
    layout: &mut IndicatorLayout<'_, impl IndicatorPanes>,
    name: &str,
    runtime: &'static dyn ScriptRuntime,
) {
    let running = layout.registry.script_slots(name).next().is_some();
    if !is_javascript(name) || (running && layout.saved_order(name).is_some()) {
        return;
    }
    let replaced = layout.library.index_of(name);
    let source = replaced.and_then(|index| layout.library.read(index)?.ok());
    let script = source.and_then(|source| JsScript::load(runtime, &source).ok());
    // Its file was not watched while no slot ran it, so the file as it is now
    // says what the values mean.
    if let Some(script) = script {
        let declared = script.declaration().inputs.clone();
        layout.orders.remember(name, declared);
    }
}

/// Reload every slot running `document` with its new source, each keeping the
/// inputs the trader set: values follow their input's name, on the layouts
/// that save them too.
pub fn publish(
    layout: &mut IndicatorLayout<'_, impl IndicatorPanes>,
    document: &ScriptDocument,
    runtime: &'static dyn ScriptRuntime,
) {
    let owners: Vec<TabSlot> = layout.registry.script_slots(&document.id).collect();
    let declared = JsScript::load(runtime, &document.source)
        .ok()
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

/// Carry out what the panes' workers said since the last poll about the
/// files they ran.
fn settle_checks(manager: &mut IndicatorManager, panes: &mut impl IndicatorPanes) {
    let mut checked = BTreeSet::new();
    for at in panes.addresses() {
        let slots = panes.views_mut(at).map(IndicatorViews::take_checked);
        let Some(pane) = panes.pane(at) else {
            continue;
        };
        for slot in slots.unwrap_or_default() {
            let owner = TabSlot {
                workspace: panes.workspace(),
                pane: pane.id,
                tab: at.0,
                side: at.1,
                slot,
            };
            // Only a slot that follows a library file says anything about it.
            let mut watches = manager.registry.script_files().iter();
            let Some(&(_, index, _)) = watches.find(|(watching, ..)| *watching == owner) else {
                continue;
            };
            checked.insert(index);
            if let Some(FileCheck::StoodIn { declared, .. }) = pane.views.file_check(slot) {
                let name = &manager.script_library.entries()[index].name;
                tracing::warn!(target: "quantick::app", schema_version = 1_u8,
                    event_code = "INDICATOR_LAST_GOOD_SHOWN", script = %name, tab = owner.tab,
                    pane = ?owner.side, action = "older_version_drawn_stale",
                    "an indicator script's file does not work; drawing the last version that did");
                // The view declares the older version's inputs, while the
                // saved values are in the order of the file's.
                if let Some(declared) = declared
                    && manager.input_orders.get(name).is_none()
                {
                    manager.input_orders.remember(name, declared.clone());
                }
            }
        }
    }
    for index in checked {
        keep_last_good(manager, &*panes, index);
    }
}

/// Keep the source every chart that answered ran clean. Where one chart draws
/// an older version, keep that one: the chart must find it after a restart, and
/// a chart that answered sooner may have replaced it. A strategy keeps none, nor
/// what the script was before it became one.
fn keep_last_good(manager: &IndicatorManager, panes: &impl IndicatorPanes, index: usize) {
    let watching = manager.registry.watching(index);
    let checks = watching.filter_map(|owner| {
        let pane = panes.pane((owner.tab, owner.side))?;
        pane.views.file_check(owner.slot)
    });
    let checks: Vec<&FileCheck> = checks.collect();
    let library = &manager.script_library;
    if checks.contains(&&FileCheck::Strategy) {
        report_not_kept(manager, index, library.forget_last_good(index));
        return;
    }
    let older = checks.iter().find_map(|check| match check {
        FileCheck::StoodIn { older, .. } => Some(older),
        FileCheck::RanClean(_) | FileCheck::Strategy => None,
    });
    let source = match (older, checks.as_slice()) {
        (Some(older), _) => older,
        (None, [first @ FileCheck::RanClean(source), rest @ ..])
            if rest.iter().all(|check| check == first) =>
        {
            source
        }
        _ => return,
    };
    report_not_kept(
        manager,
        index,
        library.keep_last_good(index, source).map(drop),
    );
}

fn report_not_kept(manager: &IndicatorManager, index: usize, done: Result<(), StoreError>) {
    if let Err(error) = done {
        tracing::warn!(target: "quantick::app", schema_version = 1_u8,
            event_code = "INDICATOR_LAST_GOOD_NOT_KEPT",
            script = %manager.script_library.entries()[index].name, error = %error,
            action = "older_copy_stays",
            "cannot update the last good version kept of an indicator script");
    }
}

/// Reload every slot whose script file changed on disk since the last poll.
pub fn reload_changed(
    manager: &mut IndicatorManager,
    panes: &mut impl IndicatorPanes,
    store: &LayoutStore,
    now: Instant,
) {
    let last_poll = manager.last_script_poll;
    let changed = manager.poll_script_files(now);
    if manager.last_script_poll != last_poll {
        settle_checks(manager, panes);
    }
    for (owner, name, text) in changed {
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
