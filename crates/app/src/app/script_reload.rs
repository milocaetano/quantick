//! Existing file-poll and worker-reload path; editor reload scheduling docks here.
use super::{TabSlot, arrangement_host::ArrangementHost, indicator_manager::IndicatorState};
use crate::indicator_worker::{IndicatorCommand, IndicatorSource};
use quantick_ui_model::script_reload::{changed_scripts, log_reload};
use std::time::Instant;

impl IndicatorState {
    pub(super) fn poll_script_files(&mut self) -> Vec<(TabSlot, String, String)> {
        let (registry, library) = (&mut self.registry, &self.script_library);
        changed_scripts(
            registry,
            library,
            &mut self.last_script_poll,
            Instant::now(),
        )
    }
}

/// Send `owner`'s pane worker `source` with the slot's saved inputs; whether
/// the pane is still there.
pub(super) fn send_reload(
    indicators: &IndicatorState,
    tabs: &mut ArrangementHost,
    store: &crate::workspace_store::LayoutStore,
    owner: TabSlot,
    source: IndicatorSource,
) -> bool {
    let saved = super::layout_wiring::saved_inputs(tabs, indicators, store, owner);
    if owner.workspace == tabs.owner()
        && let Some(tab) = tabs.by_id_mut(owner.tab)
        && let Some(pane) = tab.pane_at_mut(owner.side.index())
        && pane.id == owner.pane
    {
        pane.indicator_worker.send(match saved {
            Some(values) => IndicatorCommand::ReloadWithInputs {
                slot: owner.slot,
                source,
                values,
            },
            None => IndicatorCommand::Reload {
                slot: owner.slot,
                source,
            },
        });
        return true;
    }
    false
}

pub(super) fn reload_changed_scripts(
    indicators: &mut IndicatorState,
    tabs: &mut ArrangementHost,
    store: &crate::workspace_store::LayoutStore,
) {
    for (owner, name, text) in indicators.poll_script_files() {
        let source = IndicatorSource::Script {
            name: name.clone(),
            text,
        };
        if send_reload(indicators, tabs, store, owner, source) {
            log_reload(owner, &name);
        }
    }
}
