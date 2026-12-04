//! Filesystem and window effects around the headless layer session.
use crate::{pane::ChartPane, style::ChartStyle, tab::Tab, workspace_store::WorkspaceStore};
use quantick_layers::LayerSource;
use quantick_stores::chart_layers::{load, save};

pub(crate) fn maintain(
    workspace: &mut WorkspaceStore,
    tab: u64,
    pane: &ChartPane,
    style: &ChartStyle,
) {
    let mask = pane.layer_read().mask(style);
    let Some(flipped) = workspace.files.layers_mut().observe(tab, mask) else {
        return;
    };
    for (slot, layer) in pane
        .layers
        .registry()
        .layers()
        .iter()
        .enumerate()
        .filter(|(slot, _)| flipped & (1 << slot) != 0)
    {
        tracing::info!(target: "quantick::app", schema_version = 1_u8,
            event_code = "CHART_LAYER_SWITCHED", layer = layer.id(),
            on = mask & (1 << slot) != 0, action = "persist_switch",
            "a chart layer switch moved; recording it as the trader's choice");
    }
    save(
        workspace.files.chart_layers_path(),
        &pane.layer_read().states(style),
    );
    // Preserve the existing best-effort save contract; retries are a separate policy change.
    workspace.files.layers_mut().record(mask);
}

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
