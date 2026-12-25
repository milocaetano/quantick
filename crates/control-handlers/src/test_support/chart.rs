use super::pane::fake_viewport;
use super::{FakePane, FakeTab, FakeWindow};
use crate::addressed_pane::AddressedPanePort;
use crate::chart::{ChartPaneSource, ChartPort, ChartTab, ChartTabPane};
use crate::chart_layer::LayerRead;
use crate::chart_settings::{ChartLook, ChartStyleOwner};
use crate::lend::Lend;
use quantick_chart::pane_series::PaneSeriesRead;
use quantick_chart::style::ChartStyle;
use quantick_chart_interaction::pane::MenuIntent;
use quantick_control::annotation::PaneSideDto;
use quantick_control::error::ControlError;
use quantick_control::wire::WireU64;
use quantick_control_wire::chart::{BarProvenanceContext, ViewportSnapshot};
use quantick_control_wire::chart_settings::{ChartSettingsInput, ChartSettingsResult};
use quantick_control_wire::layers::LayerSnapshot;
use quantick_stores::candle_presets::PresetError;
use quantick_stores::config::AppConfig;

/// One fake pane read with the tab it sits on, as the window's adapter reads
/// a pane with its tab.
struct FakePaneRead<'a> {
    tab: &'a FakeTab,
    pane: &'a FakePane,
}

impl ChartPaneSource for FakePaneRead<'_> {
    fn pane_id(&self) -> u64 {
        self.pane.id
    }
    fn series(&self) -> PaneSeriesRead<'_> {
        PaneSeriesRead {
            history_prefix: &self.pane.prefix,
            state: &self.pane.state,
            spec: &self.pane.spec,
        }
    }
    fn pagination_revision(&self) -> u64 {
        self.pane.pagination_revision
    }
    fn visible_slots(&self) -> Option<(usize, usize)> {
        self.pane.visible_slots
    }
    fn viewport(&self) -> ViewportSnapshot {
        fake_viewport(self.pane)
    }
    fn history_paging(&self) -> bool {
        self.tab.history_paging
    }
    fn venue_record_starts_inside(&self, _interval_ms: i64) -> bool {
        self.pane.record_starts_inside
    }
    fn provenance(&self) -> BarProvenanceContext {
        BarProvenanceContext {
            engine_price: "exchange_trade".to_owned(),
            engine_volume: "exchange_trade".to_owned(),
            engine_side: "exchange_aggressor".to_owned(),
            venue_aggressor_split: false,
        }
    }
    fn layers(&self, _: &ChartStyle) -> Vec<LayerSnapshot> {
        self.pane
            .layers
            .iter()
            .map(|(layer, _)| layer.clone())
            .collect()
    }
    fn layer(&self, layer_id: &str, _: &ChartStyle) -> Option<LayerRead> {
        let (layer, blocked) = self
            .pane
            .layers
            .iter()
            .find(|(layer, _)| layer.id == layer_id)?;
        Some(LayerRead {
            layer: layer.clone(),
            blocked: *blocked,
        })
    }
}

impl AddressedPanePort for FakeWindow {
    type Pane = FakePane;
    fn addressed_pane(
        &mut self,
        tab_id: WireU64,
        pane_id: WireU64,
    ) -> Result<&mut FakePane, ControlError> {
        self.pane_mut(tab_id, pane_id)
    }
}

impl Lend<ChartLook> for FakeWindow {
    fn lend(&mut self) -> Box<dyn ChartStyleOwner + '_> {
        Box::new(self)
    }
}

impl ChartStyleOwner for &mut FakeWindow {
    fn apply_chart_settings(
        &mut self,
        input: ChartSettingsInput,
    ) -> Result<ChartSettingsResult, PresetError> {
        self.settings_asked.push(input);
        self.chart_settings.clone()
    }
    fn switch_chart_layer(&mut self, tab_id: u64, pane_id: u64, layer_id: &str, visible: bool) {
        let Ok(pane) = self.pane_mut(WireU64::new(tab_id), WireU64::new(pane_id)) else {
            return;
        };
        let layer = pane
            .layers
            .iter_mut()
            .find(|(layer, _)| layer.id == layer_id);
        let Some((layer, _)) = layer else { return };
        layer.requested = visible;
        self.layer_switches
            .push((pane_id, layer_id.to_owned(), visible));
    }
    /// The progress switch is kept for the pane's tab, the market it shows,
    /// the flip and price axis switches on the pane; every choice is recorded.
    fn invoke_pane_menu(
        &mut self,
        tab: u64,
        pane: u64,
        choice: MenuIntent,
    ) -> Result<(), ControlError> {
        let held = self.pane_mut(WireU64::new(tab), WireU64::new(pane))?;
        if let MenuIntent::SetPaneSwitch { id, on } = &choice {
            match id.as_str() {
                "flip_on_drag" => held.flip_on_drag = *on,
                "price_axis" => held.axis_open = *on,
                _ => {}
            }
        }
        if let MenuIntent::SetBarProgress(on) = choice {
            self.progress_off.retain(|off| *off != tab);
            if !on {
                self.progress_off.push(tab);
            }
        }
        self.menu_choices.push((pane, choice));
        Ok(())
    }
}

impl ChartPort for FakeWindow {
    fn chart_style(&self) -> &ChartStyle {
        &self.style
    }
    fn price_tag_progress(&self, tab_id: u64) -> bool {
        !self.progress_off.contains(&tab_id)
    }
}

/// The fake tab's panes read no config: they carry their own facts. The
/// first pane is the drawn, focused flow chart; the rest the time stack,
/// drawn while [`FakeTab::hidden_panes`] does not name them.
impl ChartTab for FakeTab {
    fn chart_market(&self) -> (&str, &str) {
        (&self.feed_id, &self.symbol)
    }
    fn market_clock_ms(&self) -> Option<i64> {
        self.market_clock_ms
    }
    fn visit_chart_panes(&self, _: &AppConfig, visit: &mut dyn FnMut(ChartTabPane<'_>)) {
        for (slot, pane) in self.panes.iter().enumerate() {
            visit(ChartTabPane {
                side: if slot == 0 {
                    PaneSideDto::Flow
                } else {
                    PaneSideDto::Time
                },
                pane_index: slot,
                drawn: !self.hidden_panes.contains(&pane.id),
                focused: slot == 0,
                pane: &FakePaneRead { tab: self, pane },
            });
        }
    }
}
