//! The indicator owner's worker, layout and control recipients at the frame boundary.
use super::indicator_manager::draw_legend;
use super::{layout_wiring::LayoutAdapter, workspace_runtime::WorkspaceRuntime};
use crate::canvas_layout::MAX_CANVAS_PANES;
use crate::indicator_legend::LegendAction;
use crate::pane::PaneSide;
use eframe::egui;
use quantick_chart::indicator_session::SlotId;
use quantick_ui_model::indicator_layout::IndicatorEdit;
use quantick_ui_model::indicator_manager::LegendOutcome;
use quantick_ui_model::indicator_settings::Change;
use smallvec::SmallVec;

/// The ports an indicator edit lands on: the workspace, the library, and the
/// layout chrome an edit can toast or confirm through.
pub(super) struct IndicatorWiring<'a> {
    pub(super) runtime: &'a mut WorkspaceRuntime,
    pub(super) surfaces: &'a mut crate::surfaces::Surfaces,
    #[cfg(any(feature = "scenario-harness", test))]
    pub(super) harness: &'a mut crate::harness::Harness,
}

impl IndicatorWiring<'_> {
    pub(super) fn layout(&mut self) -> LayoutAdapter<'_> {
        layout_adapter!(self.runtime, self.surfaces)
    }

    /// Attach library script `index` to the focused pane, its legend open:
    /// the toolbar's pick and `indicator.script_editor.set`'s add share it.
    pub(super) fn add_library_script_at(&mut self, index: usize) {
        self.runtime
            .active_tab_mut()
            .focused_pane_mut()
            .legend_collapsed = false;
        let target = (
            self.runtime.tabs.active_id(),
            self.runtime.active_tab().focused_side(),
        );
        let runtime = &mut *self.runtime;
        let tabs = &mut runtime.tabs;
        let pane = tabs.runtime_mut(tabs.active_index()).pane_mut(target.1);
        if let Some((_, added)) = runtime
            .indicators
            .add_library(&mut pane.core, target, index)
        {
            if let Some(attached) = added.attachment {
                self.apply_indicator_edit(IndicatorEdit::Attached(attached));
            }
            self.runtime.indicators.watch_attachment(added.watch);
        }
    }

    /// Open the indicator library on the pane at `side`. Focus moves there first:
    /// every indicator command lands on the focused pane (§11), so the library
    /// and what it attaches can only agree if the pane it was opened for has focus.
    pub(crate) fn open_indicator_picker_on(&mut self, side: PaneSide) {
        self.runtime.active_tab_mut().focus = side;
        let target = (
            self.runtime.tabs.active_id(),
            self.runtime.active_tab().focused_pane().id,
        );
        self.surfaces
            .indicator_picker
            .update(quantick_ui_model::indicator_picker::Intent::Open(target));
    }

    /// Execute persistence only after the owner has prepared the indicator edit.
    pub(super) fn apply_indicator_edit(&mut self, edit: IndicatorEdit) {
        if self.runtime.validate_target(edit.target()).is_err() {
            return;
        }
        self.layout().apply_indicator_edit(edit);
    }

    pub(super) fn apply_indicator_settings_change(&mut self, change: Change) {
        if self.runtime.validate_target(change.target()).is_err() {
            return;
        }
        let worker = change.worker_target().and_then(|target| {
            self.runtime
                .tabs
                .by_id(target.tab)
                .map(|tab| &tab.pane(target.side).indicator_worker)
        });
        let (edit, command) = change.route();
        if let (Some(worker), Some(command)) = (worker, command) {
            worker.send(command);
        }
        if let Some(edit) = edit {
            self.apply_indicator_edit(edit);
        }
    }

    /// Actions carry the pane that drew them, never a later focus lookup.
    pub(super) fn apply_indicator_legend_action(
        &mut self,
        tab_id: u64,
        side: PaneSide,
        action: LegendAction,
    ) {
        let Some(tab) = self.runtime.tabs.by_id_mut(tab_id) else {
            return;
        };
        let pane = tab.pane_mut(side);
        let pane_id = pane.id;
        let views = &mut pane.core.indicators;
        let collapsed = &mut pane.core.legend_collapsed;
        match self
            .runtime
            .indicators
            .legend(action, views, collapsed, (tab_id, side), pane_id)
        {
            LegendOutcome::None => {}
            LegendOutcome::Settings(intent) => {
                self.surfaces.indicator_settings.update(intent);
            }
            LegendOutcome::Edit(edit) => self.apply_indicator_edit(edit),
        }
    }

    pub(super) fn open_settings(&mut self, slot: u64) -> bool {
        let at = self.runtime.target_slot(SlotId(slot));
        self.apply_indicator_legend_action(at.tab, at.side, LegendAction::OpenSettings(at.slot));
        self.surfaces.indicator_settings.model_state.target() == Some(at)
    }

    /// Hook requests are resolved at their original frame phase; a pane's
    /// are asks its canvas settles. Answers the hook's guide switch, as a
    /// control-action input: the window carries it out through its gateway.
    pub(super) fn service_indicator_requests(&mut self) -> Vec<serde_json::Value> {
        #[cfg(any(feature = "scenario-harness", test))]
        {
            let tab_id = self.runtime.tabs.active_id();
            let tab = &self.runtime.tabs[self.runtime.tabs.active_index()];
            if let Some(intents) = self.runtime.indicators.autostart(
                tab_id,
                (
                    tab.focused_side(),
                    tab.focused_pane().id,
                    tab.focused_pane().indicators.all(),
                ),
                (tab.flow_pane.id, tab.flow_pane.indicators.all()),
                self.harness.settings_autostart(),
            ) {
                for intent in intents {
                    self.surfaces.indicator_settings.update(intent);
                }
                self.harness.settings_autostart_opened();
            }
        }
        #[cfg(any(feature = "scenario-harness", test))]
        if let Some(index) = self.harness.indicator_mouse_line() {
            let flow = &self.runtime.active_tab().flow_pane;
            let target = flow
                .indicators
                .all()
                .get(index)
                .map(|view| (flow.id, view.slot));
            if let Some((pane_id, slot)) = target {
                self.harness.indicator_mouse_line_opened();
                let tab_id = self.runtime.tabs.active_id();
                return vec![guide_input(tab_id, pane_id, slot, true)];
            }
        }
        Vec::new()
    }

    pub(super) fn draw_indicator_surfaces(&mut self, ctx: &egui::Context) {
        #[cfg(any(feature = "scenario-harness", test))]
        {
            let tab = &self.runtime.tabs[self.runtime.tabs.active_index()];
            if let Some(intent) = self.runtime.indicators.first_editable(
                self.runtime.tabs.active_id(),
                (tab.flow_pane.id, tab.flow_pane.indicators.all()),
                self.harness.wants_indicator_settings_dialog(),
                self.surfaces
                    .indicator_settings
                    .model_state
                    .dialog()
                    .is_some(),
            ) {
                self.surfaces.indicator_settings.update(intent);
                self.harness.indicator_settings_dialog_opened();
            }
        }
        let target = self.surfaces.indicator_settings.model_state.target();
        let valid_target = target.filter(|target| self.runtime.validate_target(*target).is_ok());
        let view = valid_target.and_then(|target| {
            self.runtime
                .tabs
                .by_id_mut(target.tab)
                .and_then(|tab| tab.pane_at_mut(target.side.index()))
                .filter(|pane| pane.id == target.pane)
                .and_then(|pane| pane.indicators.view_mut(target.slot))
        });
        let kind = valid_target.and_then(|target| self.runtime.indicators.registry.kind(target));
        let mut facet =
            crate::surfaces::BorrowedSurfaceEnv::Indicators(crate::surfaces::IndicatorPanelEnv {
                target: valid_target,
                view,
                kind,
                presets: &mut self.runtime.indicators.indicator_presets,
                presets_path: self.runtime.workspace.files.indicator_presets_path(),
            });
        let response = self.surfaces.draw_slot_unscoped_with_env(
            quantick_ui_model::Slot::EditorDialogs,
            &mut crate::surfaces::ViewContext { ctx, ui: None },
            Some(&mut facet),
        );
        for effect in response.model_effects {
            if let quantick_ui_model::HostEffect::IndicatorSettings(effects) = effect {
                for change in effects.changes {
                    self.apply_indicator_settings_change(change);
                }
            }
        }
        let tab_id = self.runtime.tabs.active_id();
        let tab = self.runtime.active_tab();
        let (split, shown) = (tab.shows_context_charts(), tab.context_panes_shown());
        let sides: SmallVec<[PaneSide; MAX_CANVAS_PANES]> = tab.sides().collect();
        let mut pending = Vec::new();
        for side in sides {
            let visible = !matches!(side, PaneSide::Time(slot) if !split || slot >= shown);
            let tab = self.runtime.active_tab();
            let pane = tab.pane(side);
            let position_open = visible
                && pane.frame.chart_area.is_some()
                && pane.paper_hud_anchor().is_some()
                && tab.paper.position_summary().is_some();
            let tabs = &mut self.runtime.tabs;
            let pane = tabs.runtime_mut(tabs.active_index()).pane_mut(side);
            for action in draw_legend(
                &self.surfaces.indicator_settings.model_state,
                ctx,
                pane,
                (tab_id, side),
                visible,
                position_open,
            ) {
                pending.push((side, action));
            }
        }
        // Do not interleave mutations with drawing legends on other panes.
        for (side, action) in pending {
            self.apply_indicator_legend_action(tab_id, side, action);
        }
    }
}

/// The `indicator.guide.set` input that switches `slot`'s mouse-following
/// line on the pane `pane_id` of tab `tab_id`.
pub(super) fn guide_input(
    tab_id: u64,
    pane_id: u64,
    slot: SlotId,
    enabled: bool,
) -> serde_json::Value {
    serde_json::json!({"tab_id":tab_id.to_string(),"pane_id":pane_id.to_string(),"slot_id":slot.0.to_string(),"enabled":enabled})
}
