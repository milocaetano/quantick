//! Runtime-owned launch scenario operations executed on [`WorkspaceRuntime`].
#![cfg(any(feature = "scenario-harness", test))]

use quantick_chart::indicator_session::IndicatorSource;
use quantick_orderflow::LaneSide;
use quantick_session::tab_shell::TabShell;
use quantick_ui_model::launch_scenario::Op;

use crate::workspace_runtime::WorkspaceRuntime;

/// Apply a launch-scenario [`Op`] that only touches [`WorkspaceRuntime`].
/// Returns `Some(op)` untouched when `op` targets a UI surface, report, or
/// gateway call owned by the shell.
pub fn apply_runtime_op<S: TabShell>(runtime: &mut WorkspaceRuntime<S>, op: Op) -> Option<Op> {
    match op {
        Op::Bubbles => runtime
            .active_tab_mut()
            .tape_mut()
            .hold_for_run(|held| held.bubbles = Some(true)),
        Op::Invert => {
            for pane in runtime.active_tab_mut().panes_mut() {
                for side in [LaneSide::Trail, LaneSide::Tape] {
                    pane.price_view_mut(side).set_inverted(true);
                }
            }
        }
        Op::Window(window) => runtime
            .active_tab_mut()
            .tape_mut()
            .hold_for_run(|held| held.window = Some(window)),
        Op::Style(style) => runtime.footprint_config.style = style,
        Op::CandleWidth(px) => runtime
            .active_tab_mut()
            .flow_pane
            .model
            .viewport
            .open_at_px_per_bar(px),
        Op::Budget(n) => {
            for tab in runtime.tabs.iter_mut() {
                tab.tape_mut().set_primitive_budget(n);
            }
        }
        Op::Starve(ms) => {
            for tab in runtime.tabs.iter_mut() {
                tab.tape_mut().set_starve_tape_after_ms(ms);
            }
        }
        Op::Native(id) => {
            runtime
                .active_tab_mut()
                .flow_pane
                .add_indicator(IndicatorSource::Native {
                    id: id.to_owned(),
                    values: Vec::new(),
                });
        }
        Op::CollapseLegend => {
            runtime.active_tab_mut().focused_pane_mut().legend_collapsed = true;
        }
        Op::Layout(layout) => runtime.active_tab_mut().set_layout(layout),
        Op::FoldContext(upper) => runtime.active_tab_mut().canvas.fold_context_pane(upper),
        Op::Toast(text) => runtime
            .tabs
            .runtime_mut(0)
            .paper
            .show_toast(text.to_owned()),
        other => return Some(other),
    }
    None
}
