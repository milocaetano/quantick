//! Native targets for transient scenario commands.
use super::GatewayPort;
#[cfg(any(feature = "scenario-harness", test))]
use crate::paper_report::ReportHarness;
use quantick_stores::indicator_state::SavedKind;
use quantick_ui_model::launch_scenario::{self, Op};
use quantick_workspace::canvas_layout::CanvasLayout;
use std::path::Path;

pub(super) struct Desk<'a, D>(pub &'a mut D);

impl<D: GatewayPort> launch_scenario::Desk for Desk<'_, D> {
    fn flow_address(&mut self) -> (u64, u64) {
        let runtime = self.0.workspace_calls().bound().runtime;
        (runtime.tabs.active_id(), runtime.active_tab().flow_pane.id)
    }
    fn has_layout(&mut self, name: &str) -> bool {
        self.0
            .workspace()
            .layout_state()
            .layouts()
            .by_name(name)
            .is_some()
    }
    fn has_script(&mut self, name: &str) -> bool {
        self.0
            .workspace_calls()
            .bound()
            .runtime
            .indicators
            .script_library
            .index_of(name)
            .is_some()
    }
    fn canvas_layout(&mut self) -> CanvasLayout {
        self.0
            .workspace_calls()
            .bound()
            .runtime
            .active_tab()
            .canvas
            .layout
    }
    fn workspace_menu(&mut self, value: &str) -> bool {
        let owners = self.0.workspace_calls().bound();
        owners
            .chrome
            .window_menu
            .tab_workspace
            .stage(owners.runtime.tabs.active_id(), value)
    }
    fn apply(&mut self, op: Op) {
        let desk = &mut *self.0;
        let owners = desk.workspace_calls().bound();
        let Some(op) = quantick_shell_runtime::launch_ops::apply_runtime_op(owners.runtime, op)
        else {
            return;
        };
        let runtime = owners.runtime;
        let tz = runtime.tz;
        let tab = runtime.active_tab_mut();
        match op {
            Op::Call((id, input)) => {
                _ = desk.run_hook_action(
                    id,
                    input,
                    quantick_control_wire::local_invoke::ActionOrigin::LaunchHook,
                );
            }
            Op::PaneLayouts(names) => desk
                .workspace_calls()
                .bound()
                .layout()
                .apply_pane_layouts_hook(&names),
            Op::RenameLayout => {
                let active = runtime.layout_state().focused_pane_layout();
                desk.workspace_calls()
                    .bound()
                    .layout()
                    .begin_layout_rename(active);
            }
            Op::DeleteLayout => {
                let active = runtime.layout_state().focused_pane_layout();
                _ = desk
                    .workspace_calls()
                    .bound()
                    .layout()
                    .apply_strip_action(crate::layout_strip::StripAction::Delete(active));
            }
            Op::Script(name) => add_script(desk, name),
            Op::Dock(name) => owners.surfaces.dock.open_tab(name),
            Op::Report => report_op(tab, |report, env| report.autostart_report(env)),
            Op::ReportScroll(value) => tab.paper.arm_report_scroll_probe(&value),
            Op::Calendar(days) => {
                report_op(tab, |report, env| report.autostart_calendar(days, env))
            }
            Op::LedgerScope(scope) => tab.paper.account_mut().report.set_ledger_scope(scope),
            Op::LedgerPages(pages) => tab.paper.account_mut().report.autostart_ledger_pages(pages),
            Op::FoldLedger => report_op(tab, |report, env| report.autostart_folded_days(tz, env)),
            Op::ReportList(open) => tab.paper.account_mut().report.set_report_list_open(open),
            Op::PaneMenu(intent) => {
                owners
                    .surfaces
                    .remove_chart
                    .update_scoped(runtime.tabs.active_id(), intent);
            }
            Op::Export(path) => desk.workspace_file().export_workspace_to(Path::new(&path)),
            Op::Import(path) => desk
                .workspace_file()
                .import_workspace_from(Path::new(&path)),
            Op::Bubbles
            | Op::Invert
            | Op::Window(_)
            | Op::Style(_)
            | Op::CandleWidth(_)
            | Op::Budget(_)
            | Op::Starve(_)
            | Op::Native(_)
            | Op::CollapseLegend
            | Op::Layout(_)
            | Op::FoldContext(_)
            | Op::Toast(_) => {}
        }
    }
}
/// Run `op` on the active tab's report with the account's environment.
fn report_op(
    tab: &mut crate::shell::Tab,
    op: impl FnOnce(&mut crate::paper_report::ReportState, &crate::paper_report::ReportEnv<'_>),
) {
    let (report, env) = tab.paper.account_mut().report_parts();
    op(report, &env);
}

fn add_script(desk: &mut impl GatewayPort, name: String) {
    let runtime = desk.workspace_calls().bound().runtime;
    let tab = runtime.tabs.active_id();
    let side = runtime.active_tab().focused_side();
    if let Some(slot) = desk
        .workspace_calls()
        .bound()
        .layout()
        .indicator_layout()
        .add((tab, side), &SavedKind::Script { name })
    {
        let runtime = desk.workspace_calls().bound().runtime;
        if let Some(pane) = runtime.tabs.by_id(tab).map(|at| at.pane(side).id) {
            let slot = quantick_chart::indicator_registry::TabSlot {
                workspace: runtime.id(),
                pane,
                tab,
                side,
                slot,
            };
            runtime.indicators.registry.exclude_from_layout(slot);
        }
    }
}
