//! `quantick-cli control <capability> <session.csv> <rule>`: answer a named
//! read capability from a recorded session, with no window.
//!
//! The capability is the control plane's own: the chart family's handler,
//! docked in the same `ProjectionRegistry` the window docks it into, reads
//! this host through the ports it names. The host is one tab with one pane
//! holding the series [`crate::replay::play`] built, so the answer is the
//! handler's, over real bars. What a window alone knows (its viewport) is
//! reported as unavailable (`geometry_available: false`), never invented.
//!
//! Only the capabilities whose ports this host can answer are docked: today
//! `chart.summary`. The registry's own list is what an unknown name is
//! refused with.

use std::sync::Arc;
use std::time::Duration;

use quantick_chart::pane_series::PaneSeriesRead;
use quantick_chart::style::ChartStyle;
use quantick_control::annotation::PaneSideDto;
use quantick_control::id::{InstanceId, SnapshotScopeId};
use quantick_control::limits::CONTROL_RUNTIME_ID_BYTES;
use quantick_control::wire::WireU64;
use quantick_control::wire::canonical_decimal;
use quantick_control_handlers::OpenTabs;
use quantick_control_handlers::TabDirectory;
use quantick_control_handlers::chart::{
    ChartPaneSource, ChartPort, ChartTab, ChartTabPane, register,
};
use quantick_control_handlers::chart_layer::LayerRead;
use quantick_control_handlers::feed_source::{SideOrigin, market_data_provenance};
use quantick_control_host::clock::HostClock;
use quantick_control_host::projection::ProjectionRegistry;
use quantick_control_wire::chart::{BarProvenanceContext, ViewportSnapshot};
use quantick_control_wire::layers::LayerSnapshot;
use quantick_stores::config::AppConfig;
use rust_decimal::Decimal;

use crate::replay::{Played, play};
use crate::{CliError, refuse};

/// The one tab and pane id of a replayed session.
const ID: u64 = 1;

/// A clock that is told nothing: a capture's stamp and timing are not part of
/// the answer this command prints.
struct NoClock;

impl HostClock for NoClock {
    fn unix_ms(&self) -> i64 {
        0
    }
    fn monotonic(&self) -> Duration {
        Duration::ZERO
    }
}

/// One tab, one pane, one played session.
struct Host {
    played: Played,
    config: AppConfig,
    style: ChartStyle,
}

impl TabDirectory for Host {
    fn active_tab_index(&self) -> usize {
        0
    }
    fn tab_position(&self, tab_id: u64) -> Option<usize> {
        (tab_id == ID).then_some(0)
    }
    fn tab_id_at(&self, _index: usize) -> u64 {
        ID
    }
}

impl OpenTabs for Host {
    type Tab = Self;
    type Workspace = Self;
    fn tab_count(&self) -> usize {
        1
    }
    fn open_tab(&self, _index: usize) -> Option<&Self> {
        Some(self)
    }
    fn config(&self) -> &AppConfig {
        &self.config
    }
    fn rail_magnet(&self) -> bool {
        false
    }
    fn workspace_reads(&self) -> &Self {
        self
    }
}

impl ChartPort for Host {
    fn price_tag_progress(&self, _tab_id: u64) -> bool {
        false
    }
    fn chart_style(&self) -> &ChartStyle {
        &self.style
    }
}

impl ChartTab for Host {
    fn chart_market(&self) -> (&str, &str) {
        ("replay", self.played.symbol())
    }
    fn market_clock_ms(&self) -> Option<i64> {
        None
    }
    fn visit_chart_panes(&self, _: &AppConfig, visit: &mut dyn FnMut(ChartTabPane<'_>)) {
        visit(ChartTabPane {
            side: PaneSideDto::Flow,
            pane_index: 0,
            // No window: nothing is laid out or on screen.
            drawn: false,
            focused: false,
            pane: self,
        });
    }
}

impl ChartPaneSource for Host {
    fn pane_id(&self) -> u64 {
        ID
    }
    fn series(&self) -> PaneSeriesRead<'_> {
        self.played.series.read(&self.played.spec)
    }
    fn pagination_revision(&self) -> u64 {
        0
    }
    fn visible_slots(&self) -> Option<(usize, usize)> {
        None
    }
    fn viewport(&self) -> ViewportSnapshot {
        ViewportSnapshot {
            geometry_available: false,
            visible_start_slot: WireU64::new(0),
            visible_end_slot_exclusive: WireU64::new(0),
            pixels_per_bar: canonical_decimal(Decimal::ZERO),
            right_edge_bar: canonical_decimal(Decimal::ZERO),
            follows_live: false,
            price_auto_fit: false,
            price_axis_inverted: false,
            price_axis_flip_on_drag: None,
            price_axis_open: None,
            trades: None,
            price_follows_live: None,
            price_range: None,
            chart_width_px: None,
            tape: None,
        }
    }
    fn history_paging(&self) -> bool {
        false
    }
    fn venue_record_starts_inside(&self, _interval_ms: i64) -> bool {
        false
    }
    fn provenance(&self) -> BarProvenanceContext {
        let side = SideOrigin::of(&self.config, "replay", Some(&self.played.header));
        let provenance = market_data_provenance(true, &side);
        BarProvenanceContext {
            engine_price: provenance.price,
            engine_volume: provenance.volume,
            engine_side: provenance.aggressor_side,
            // The venue candles' own aggressor split: a replay holds none.
            venue_aggressor_split: false,
        }
    }
    fn layers(&self, _: &ChartStyle) -> Vec<LayerSnapshot> {
        Vec::new()
    }
    fn layer(&self, _: &str, _: &ChartStyle) -> Option<LayerRead> {
        None
    }
}

fn registry() -> Result<ProjectionRegistry<Host>, CliError> {
    let mut registry = ProjectionRegistry::new(Arc::new(NoClock));
    register(&mut registry).map_err(|e| refuse(e.to_string()))?;
    Ok(registry)
}

/// The capabilities this host answers, as the registry names them.
pub fn capabilities() -> Result<Vec<String>, CliError> {
    Ok(registry()?
        .descriptors()
        .map(|d| d.scope_id.to_string())
        .collect())
}

/// The `control` subcommand: `<capability> <session.csv> <rule>` in, the
/// capability's typed answer out as JSON.
pub fn run(args: &[String]) -> Result<String, CliError> {
    let [capability, path, rule] = args else {
        return Err(refuse(
            "usage: quantick-cli control <capability> <session.csv> <rule>",
        ));
    };
    let mut registry = registry()?;
    let known = capabilities()?;
    if !known.contains(capability) {
        return Err(refuse(format!(
            "unknown capability `{capability}`; available: {}",
            known.join(", ")
        )));
    }
    let played = play(path, rule)?;
    // `provider` is a required field; the recording header decides the side
    // origin whatever it names, so the feed claims no live venue of its own.
    let config = serde_json::json!({
        "default_feed": "replay",
        "default_symbol": played.symbol(),
        "feeds": [{ "id": "replay", "name": "replay", "provider": "metatrader",
                    "symbols": [played.symbol()] }],
    });
    let config = serde_json::from_value(config).map_err(|e| refuse(e.to_string()))?;
    let host = Host {
        played,
        config,
        style: ChartStyle::default(),
    };
    let scope = SnapshotScopeId::new(capability.as_str()).map_err(|e| refuse(e.to_string()))?;
    let instance = InstanceId::from_bytes([0; CONTROL_RUNTIME_ID_BYTES]);
    let capture = registry
        .capture(&host, &instance, std::slice::from_ref(&scope))
        .map_err(|e| refuse(e.message))?
        .into_serialized()
        .map_err(|e| refuse(e.to_string()))?;
    let answer = capture
        .scopes
        .get(&scope)
        .ok_or_else(|| refuse("the capture held no answer"))?;
    serde_json::to_string_pretty(&answer.value)
        .map(|json| json + "\n")
        .map_err(|e| refuse(e.to_string()))
}
