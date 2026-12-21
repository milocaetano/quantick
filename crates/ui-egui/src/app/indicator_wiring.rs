//! The indicator owner's worker, layout and control recipients at the frame boundary.
use super::indicator_manager::draw_legend;
use super::workspace_runtime::WorkspaceRuntime;
use crate::canvas_layout::MAX_CANVAS_PANES;
use crate::indicator_legend::LegendAction;
use crate::pane::PaneSide;
use eframe::egui;
use quantick_control_wire::command::Invoke;
use quantick_shell_runtime::indicator_ops::{HandIndicator as Hand, apply_legend_action, pane_act};
use quantick_shell_runtime::workspace_owners as owners;
use quantick_ui_model::indicator_settings::Change;
use quantick_ui_model::{indicator_layout::IndicatorEdit, indicator_manager::LegendOutcome};
use smallvec::SmallVec;

/// The ports an indicator edit lands on: the workspace, the library, and the
/// layout chrome an edit can toast or confirm through.
pub(crate) struct IndicatorWiring<'a> {
    pub(super) runtime: &'a mut WorkspaceRuntime,
    pub(super) surfaces: &'a mut crate::surfaces::Surfaces,
    #[cfg(any(feature = "scenario-harness", test))]
    pub(super) harness: &'a mut crate::harness::Harness,
}

impl IndicatorWiring<'_> {
    /// Attach library script `index` to the focused pane, its legend open.
    pub(super) fn add_library_script_at(&mut self, index: usize) {
        owners::add_library_script(self.runtime, super::layout_lender(self.surfaces), index);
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
        owners::apply_indicator_edit(self.runtime, super::layout_lender(self.surfaces), edit);
    }

    pub(super) fn apply_indicator_settings_change(&mut self, change: Change) {
        owners::apply_settings_change(self.runtime, super::layout_lender(self.surfaces), change);
    }

    /// Actions carry the pane that drew them, never a later focus lookup. An
    /// eye or a close is the call an agent reaches for it, for the window to
    /// run as the hand; the rest settles here.
    pub(super) fn apply_indicator_legend_action(
        &mut self,
        tab_id: u64,
        side: PaneSide,
        action: LegendAction,
    ) -> Option<Invoke> {
        let at = (tab_id, side);
        match pane_act(self.runtime, at, action) {
            Some(Hand::Call(call)) => return Some(call),
            Some(Hand::Edit(edit)) => {
                self.apply_indicator_edit(edit);
                return None;
            }
            None => {}
        }
        match apply_legend_action(self.runtime, tab_id, side, action) {
            LegendOutcome::None => {}
            LegendOutcome::Settings(intent) => _ = self.surfaces.indicator_settings.update(intent),
            LegendOutcome::Edit(edit) => self.apply_indicator_edit(edit),
        }
        None
    }

    /// Hook requests are resolved at their original frame phase; a pane's
    /// are asks its canvas settles. Answers the hook's guide switch, as the
    /// call the window invokes through its gateway.
    pub(super) fn service_indicator_requests(
        &mut self,
    ) -> Vec<quantick_control_wire::command::Invoke> {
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
                return vec![quantick_control_wire::indicator_guide::set(
                    tab_id, pane_id, slot.0, true,
                )];
            }
        }
        Vec::new()
    }

    pub(super) fn draw_indicator_surfaces(&mut self, ctx: &egui::Context) -> Vec<Invoke> {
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
        (pending.into_iter())
            .filter_map(|(side, action)| self.apply_indicator_legend_action(tab_id, side, action))
            .collect()
    }
}
