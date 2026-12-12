//! Bind editor requests and its bounded validation worker to existing chart slots.
use super::indicator_wiring::IndicatorWiring;
use super::{arrangement_host::ArrangementHost, indicator_manager::IndicatorState};
use crate::{indicator_worker::IndicatorSource, surfaces::Surfaces};
use quantick_control_handlers::indicator_host::{IndicatorRefusal, NumericInputGate, ScriptView};
use quantick_control_handlers::wire::script_editor::{
    NumericValue, capture_numeric_inputs, update_numeric_input,
};
use quantick_stores::script_library::{ScriptDocument, ScriptEditorAction, ScriptLibraryPort};
use quantick_ui_model::script_editor::{Effect, Intent};
use quantick_ui_model::script_editor_host::{self as host, EditorHost};
use std::time::Instant;

/// The slot script `id` holds on the active tab's focused pane.
fn attached_target(
    indicators: &IndicatorState,
    tabs: &ArrangementHost,
    id: &str,
) -> Option<super::TabSlot> {
    let pane = tabs[tabs.active_index()].focused_pane().id;
    let (workspace, tab) = (tabs.owner(), tabs.active_id());
    let mut owners = indicators.registry.script_slots(id);
    owners.find(|owner| owner.workspace == workspace && owner.tab == tab && owner.pane == pane)
}

pub(super) fn set_numeric_input(
    wiring: &mut IndicatorWiring<'_>,
    id: &str,
    name: &str,
    value: NumericValue,
) -> Result<(), IndicatorRefusal> {
    let editor = wiring.surfaces.script_editor.model_state.editor();
    let target = attached_target(&wiring.runtime.indicators, &wiring.runtime.tabs, id);
    let pane = wiring.runtime.active_tab().focused_pane();
    let view = target.map_or(ScriptView::NotAttached, |target| {
        let mut views = pane.indicators.all().iter();
        match views.find(|view| view.slot == target.slot) {
            None => ScriptView::NotLoaded,
            Some(view) => ScriptView::Loaded {
                stale: view.stale.is_some(),
                inputs_ready: editor.inputs_ready(&view.descriptor.inputs),
                view: (target, view),
            },
        }
    });
    let (target, view) = NumericInputGate {
        script_open: (editor.document.as_ref()).is_some_and(|document| document.id == id),
        settings_open: (wiring.surfaces.indicator_settings.model_state.dialog()).is_some(),
        diagnostics: editor.diagnostics.is_some(),
        view,
    }
    .admit()?;
    let saved = super::layout_wiring::saved_inputs(
        &wiring.runtime.tabs,
        &wiring.runtime.indicators,
        wiring.runtime.workspace.files.layouts(),
        target,
    )
    .ok_or(IndicatorRefusal::InputsUnavailable)?;
    let values = update_numeric_input(&view.descriptor.inputs, &saved, name, &value)
        .map_err(|error| IndicatorRefusal::Rejected(error.to_string()))?;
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
    let runtime = &*wiring.runtime;
    ScriptLibraryPort::read(&runtime.indicators.script_library, id)
        .map_err(|error| IndicatorRefusal::Rejected(error.to_string()))?;
    let index = (runtime.indicators.script_library)
        .index_of(id)
        .ok_or(IndicatorRefusal::UnknownLibraryScript)?;
    if attached_target(&wiring.runtime.indicators, &wiring.runtime.tabs, id).is_none() {
        wiring.add_library_script_at(index);
    }
    Ok(())
}

pub(super) fn inspect(
    surfaces: &Surfaces,
    indicators: &IndicatorState,
    tabs: &ArrangementHost,
    store: &crate::workspace_store::LayoutStore,
    offset: usize,
    limit: usize,
) -> quantick_control_handlers::wire::script_editor::EditorResult {
    let mut result = quantick_control_handlers::wire::script_editor::capture(
        surfaces.script_editor.model_state.editor(),
        indicators.script_library.entries(),
        offset,
        limit,
    );
    if let Some(document) = &result.document {
        let pane = tabs[tabs.active_index()].focused_pane();
        if let Some(owner) = attached_target(indicators, tabs, &document.id)
            && let Some(view) = pane
                .indicators
                .all()
                .iter()
                .find(|view| view.slot == owner.slot)
            && surfaces
                .script_editor
                .model_state
                .editor()
                .inputs_ready(&view.descriptor.inputs)
            && let Some(saved) = super::layout_wiring::saved_inputs(tabs, indicators, store, owner)
        {
            result.numeric_inputs = capture_numeric_inputs(&view.descriptor.inputs, &saved);
        }
    }
    result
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
    pub(super) indicators: &'a mut IndicatorState,
    pub(super) tabs: &'a mut ArrangementHost,
    pub(super) store: &'a crate::workspace_store::LayoutStore,
}

impl EditorHost for EditorWiring<'_> {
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
        for owner in self.indicators.registry.script_slots(&document.id) {
            let source = IndicatorSource::Script {
                name: document.id.clone(),
                text: document.source.clone(),
            };
            super::script_reload::send_reload(
                &*self.indicators,
                self.tabs,
                self.store,
                owner,
                source,
            );
        }
    }
    fn validate(&mut self, revision: u64, document: ScriptDocument) -> Result<(), String> {
        let (sender, receiver) = std::sync::mpsc::sync_channel(1);
        std::thread::Builder::new()
            .name("quantick-script-validator".into())
            .spawn(move || {
                let _ = sender.send(host::validation(revision, document));
            })
            .map_err(|error| format!("cannot validate source: {error}"))?;
        self.surfaces.script_editor.view.compilation = Some((revision, receiver));
        Ok(())
    }
}

pub(super) fn frame(
    surfaces: &mut Surfaces,
    indicators: &mut IndicatorState,
    tabs: &mut ArrangementHost,
    store: &crate::workspace_store::LayoutStore,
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
            crate::surfaces::toast::note(&mut host.surfaces.toast, error, now);
        }
    }
    let view = &mut host.surfaces.script_editor.view;
    if let Some(intent) = host::completion(&mut view.compilation) {
        host::settle(&mut host, intent);
    }
    let epoch = host.surfaces.script_editor.view.epoch;
    let elapsed = now.saturating_duration_since(epoch).as_millis();
    host::settle(
        &mut host,
        Intent::Tick(u64::try_from(elapsed).unwrap_or(u64::MAX)),
    );
}
