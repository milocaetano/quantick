//! Layer discovery over the same catalog the pane menus use, and
//! `layers.visibility.set`: one pane's layer switched the way its menu
//! switches it.
//!
//! Each tab lends its panes through [`ChartTab`]; the pane reads its own
//! layers ([`crate::chart::ChartPaneSource::layers`]) because only it knows
//! which are switched on. What the scope bounds, which address a call names
//! and the refusal when it names nothing, what is refused, what changed and
//! what the journal keeps are decided here.
use crate::call::{Call, CallCx, CallSpec, answer, dock_call};
use quantick_control::{
    error::{ControlError, codes},
    id::{ErrorCode, ModuleId, SnapshotScopeId},
    registry::{ModuleDescriptor, RegistryError},
    wire::WireU64,
};
use quantick_control_host::{
    journal::NewEvent,
    projection::{CaptureContext, ProjectionRegistryError},
};
use quantick_control_wire::layers::{
    EVENT_KIND, LayersSnapshot, MAX_SNAPSHOT_PANES, MODULE_ID, PaneLayersSnapshot, SCOPE_ID,
    SET_VISIBILITY, SetVisibilityInput, VisibilityResult,
};
use serde_json::json;

use crate::JournalAccess;
use crate::chart::{ChartPort, ChartTab, MissingPane, visit_chart_pane, visit_chart_panes};
use crate::chart_layer::LayerRead;
use crate::chart_settings::ChartLook;
use crate::lend::Lend;
use crate::tabs::OpenTabs;
use quantick_control_host::{actions::ActionRegistry, projection::ProjectionRegistry};

/// Dock `layers.visibility.set`.
///
/// # Errors
/// A capability already docked.
pub fn register<
    H: OpenTabs<Tab: ChartTab, Workspace: ChartPort> + Lend<ChartLook> + ?Sized,
    A: JournalAccess,
>(
    registry: &mut ActionRegistry<H, A>,
) -> Result<(), RegistryError> {
    dock_call::<SetVisibilityInput, _, _>(registry)
}

/// Dock the layers module and its `layers.visibility` scope.
///
/// # Errors
/// A module or scope already docked.
pub fn register_scope<H>(
    registry: &mut ProjectionRegistry<H>,
) -> Result<(), ProjectionRegistryError>
where
    H: OpenTabs<Tab: ChartTab, Workspace: ChartPort> + ?Sized + 'static,
{
    let module = crate::ids::registry_id(ModuleId::new(MODULE_ID))?;
    registry.register_module(
        ModuleDescriptor {
            id: module.clone(),
            title: "Chart layers".to_owned(),
            description: "Registered chart visibility and availability, including hidden panes."
                .to_owned(),
        },
        snapshot::<H>,
    )?;
    registry.register_scope(crate::ids::registry_id(SnapshotScopeId::new(SCOPE_ID))?, module, 1,
        "Layer visibility", "Bounded registered layer discovery and requested/effective visibility per stable pane ID; grid belongs to each pane.",
        &["observe", "observe.workspace", "observe.market"], project::<H>)
}

/// Every pane's registered layers, tab by tab, hidden panes included. Past
/// [`MAX_SNAPSHOT_PANES`] a pane is counted rather than listed: it can still
/// be addressed by id.
pub fn snapshot<H: OpenTabs<Tab: ChartTab, Workspace: ChartPort> + ?Sized>(
    host: &H,
) -> LayersSnapshot {
    let mut panes = Vec::new();
    let mut omitted = 0;
    let style = host.workspace_reads().chart_style();
    visit_chart_panes(host, &mut |entry, _| {
        if panes.len() == MAX_SNAPSHOT_PANES {
            omitted += 1;
            return;
        }
        panes.push(PaneLayersSnapshot {
            tab_id: WireU64::new(entry.tab_id),
            pane_id: WireU64::new(entry.pane.pane_id()),
            layers: entry.pane.layers(style),
        });
    });
    LayersSnapshot {
        panes,
        omitted_panes: WireU64::new(omitted),
    }
}

fn project<H: OpenTabs<Tab: ChartTab, Workspace: ChartPort> + ?Sized>(
    host: &H,
    _: CaptureContext,
) -> LayersSnapshot {
    snapshot(host)
}

/// The layer a call names, as the pane's menu reads it, or the refusal
/// saying which part of the address named nothing.
///
/// # Errors
/// An unknown tab, pane on that tab, or registered layer on that pane.
pub fn chart_layer<H: OpenTabs<Tab: ChartTab, Workspace: ChartPort> + ?Sized>(
    host: &H,
    tab_id: WireU64,
    pane_id: WireU64,
    layer_id: &str,
) -> Result<LayerRead, ControlError> {
    let (mut read, style) = (None, host.workspace_reads().chart_style());
    visit_chart_pane(host, tab_id.get(), pane_id.get(), &mut |entry| {
        read = entry.pane.layer(layer_id, style);
    })
    .map_err(|missing| match missing {
        MissingPane::Tab => crate::tabs::no_tab(tab_id.get()),
        MissingPane::Pane => ControlError::invalid_request(
            "layer visibility names an unknown pane on the requested tab",
        ),
    })?;
    read.ok_or_else(|| {
        ControlError::invalid_request("layer visibility names an unknown registered layer")
    })
}

impl<H> Call<H> for SetVisibilityInput
where
    H: OpenTabs<Tab: ChartTab, Workspace: ChartPort> + Lend<ChartLook> + ?Sized,
{
    type Input = Self;
    type Answer = VisibilityResult;
    // Journaled below: the row names the request, which the answer does not.
    const SPEC: CallSpec = CallSpec::traced(SET_VISIBILITY);

    fn run<A: JournalAccess>(
        input: Self,
        host: &mut H,
        cx: &mut CallCx<'_, A>,
    ) -> Result<VisibilityResult, ControlError> {
        let (tab_id, pane_id) = (input.tab_id, input.pane_id);
        let before = chart_layer(host, tab_id, pane_id, &input.layer_id)?;
        if let Some(blocked) = before.blocked {
            let code = quantick_control_wire::held::static_id(ErrorCode::new(
                codes::CAPABILITY_UNAVAILABLE,
            ));
            let mut error = ControlError::new(code, blocked.explanation, false);
            error.context.details = Some(json!({ "reason": blocked.code }));
            return Err(error);
        }
        Lend::<ChartLook>::lend(host).switch_chart_layer(
            tab_id.get(),
            pane_id.get(),
            &input.layer_id,
            input.visible,
        );
        let after = chart_layer(host, tab_id, pane_id, &input.layer_id)?;
        let result = VisibilityResult {
            tab_id,
            pane_id,
            changed: before.layer.requested != after.layer.requested,
            layer: after.layer,
        };
        // Every admitted application, including a no-op, has a bounded readback.
        // The idempotency host replays keyed answers without reaching this point.
        let payload = json!({
            "connection_id": cx.actor.connection_id,
            "request_id": cx.actor.request_id,
            "result": answer(&result)?,
        });
        (cx.access).record_event(NewEvent::by(MODULE_ID, EVENT_KIND, cx.actor, payload));
        Ok(result)
    }
}

use quantick_operability::{Mapping, Source, UiBehaviour};
pub const BEHAVIOURS: &[UiBehaviour] = &[
    UiBehaviour {
        id: "layer.bubbles.toggle",
        title: "Switch the aggression bubbles on or off",
        reach: "trail capsule glyph, pane right-click layer menu, Ctrl+B",
        keys: &[(Source::LayerToggle, "Bubbles")],
        mapping: Mapping::Capabilities(&["layers.visibility.set"]),
    },
    UiBehaviour {
        id: "layer.candle_aggression.toggle",
        title: "Show discreet aggression dots over tick candles",
        reach: "pane right-click layer menu, off until switched on",
        keys: &[(
            Source::Authored,
            "the per-pane candle aggression layer is opt-in and has no glyph on a capsule or header",
        )],
        mapping: Mapping::Capabilities(&["layers.visibility.set"]),
    },
    UiBehaviour {
        id: "layer.footprint.toggle",
        title: "Switch the candle footprint on or off",
        reach: "pane capsule glyph, pane right-click layer menu, Ctrl+F",
        keys: &[(Source::LayerToggle, "Footprint")],
        mapping: Mapping::Capabilities(&["layers.visibility.set"]),
    },
    UiBehaviour {
        id: "layer.heatmap.toggle",
        title: "Switch the L2 depth map on or off",
        reach: "capsule glyph, pane right-click layer menu",
        keys: &[(Source::LayerToggle, "Heatmap")],
        mapping: Mapping::Capabilities(&["layers.visibility.set"]),
    },
    UiBehaviour {
        id: "layer.live_strip.toggle",
        title: "Switch the live depth strip on or off",
        reach: "pane header glyph, pane right-click layer menu",
        keys: &[(Source::LayerToggle, "LiveStrip")],
        mapping: Mapping::Capabilities(&["layers.visibility.set"]),
    },
    UiBehaviour {
        id: "layer.tape_bubbles.toggle",
        title: "Switch the bubbles on the tape on or off",
        reach: "tape capsule glyph, pane right-click layer menu",
        keys: &[(Source::LayerToggle, "TapeBubbles")],
        mapping: Mapping::Capabilities(&["layers.visibility.set"]),
    },
    UiBehaviour {
        id: "layer.tape_heatmap.toggle",
        title: "Switch the book on the tape on or off",
        reach: "tape capsule glyph, pane right-click layer menu",
        keys: &[(Source::LayerToggle, "TapeHeatmap")],
        mapping: Mapping::Capabilities(&["layers.visibility.set"]),
    },
    UiBehaviour {
        id: "layer.tape_only.toggle",
        title: "Give the tape its own canvas without candles",
        reach: "pane right-click layer menu; Bubbles settings, Tape only (hide trail)",
        keys: &[(
            Source::Authored,
            "the per-pane order-flow menu and settings checkbox are not pane header LayerToggle entries",
        )],
        mapping: Mapping::Capabilities(&["layers.visibility.set"]),
    },
    UiBehaviour {
        id: "layer.native_tape.toggle",
        title: "Draw the tape at execution time and price beside the candles",
        reach: "pane right-click layer menu; Bubbles settings, Native tape (execution time and price)",
        keys: &[(
            Source::Authored,
            "the per-pane order-flow menu and settings checkbox are not pane header LayerToggle entries",
        )],
        mapping: Mapping::Capabilities(&["layers.visibility.set"]),
    },
    UiBehaviour {
        id: "layer.tape_bbo_lines.toggle",
        title: "Draw the best bid and best ask as bold stepped lines on the tape",
        reach: "pane right-click layer menu; Bubbles settings, Best bid/ask lines",
        keys: &[(
            Source::Authored,
            "the per-pane order-flow menu and settings checkbox are not pane header LayerToggle entries",
        )],
        mapping: Mapping::Capabilities(&["layers.visibility.set"]),
    },
];

#[cfg(test)]
#[path = "layers_tests.rs"]
mod tests;
