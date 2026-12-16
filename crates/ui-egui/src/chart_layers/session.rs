//! Restoring the saved layer states onto every pane; filing a moved switch
//! is [`quantick_session::pane_layers::PaneLayerRead::maintain`].
use crate::{shell::Tab, style::ChartStyle};
use quantick_layers::LayerSource;
use quantick_shell_runtime::workspace_store::WorkspaceStore;
use quantick_stores::chart_layers::load;

pub(crate) fn restore(
    workspace: &mut WorkspaceStore,
    tabs: &mut crate::app::arrangement_host::ArrangementHost,
    active: usize,
    style: &mut ChartStyle,
) {
    let defaults = load(
        workspace.files.chart_layers_path(),
        &crate::pane::registered_layers(),
    );
    if defaults.is_empty() {
        tracing::error!(target: "quantick::app", schema_version = 1_u8,
            event_code = "CHART_LAYERS_UNAVAILABLE", path = %workspace.files.chart_layers_path().display(),
            action = "keep_code_defaults", "no layer visibility to apply; the shipped config did not parse");
    } else {
        for (&layer, &visible) in &defaults {
            if layer.0.source == LayerSource::Grid {
                style.canvas.grid_enabled = visible;
            }
        }
        for pane in tabs.iter_mut().flat_map(Tab::panes_mut) {
            quantick_layers::apply_states(&mut pane.layer_write(), &defaults);
        }
        tracing::info!(target: "quantick::app", schema_version = 1_u8,
            event_code = "CHART_LAYERS_RESTORED", path = %workspace.files.chart_layers_path().display(),
            off = defaults.values().filter(|visible| !**visible).count(), layers = defaults.len(),
            "chart layer visibility restored");
    }
    workspace.files.layers_mut().rebaseline(
        tabs.id_at(active),
        tabs[active].flow_pane.layer_read().mask(style),
    );
}
