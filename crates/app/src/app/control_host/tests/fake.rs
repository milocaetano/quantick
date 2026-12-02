//! A headless test double for the control port: one tab over silent feed
//! channels, default chrome, and recorders for the assistant's lanes.
//!
//! It implements the families a handler can be driven through without the
//! window — tabs, chrome, health, alerts, scripts and the deal-recording
//! default — and deliberately not the layer or gateway families, which hand
//! out the window's own owners. A handler whose
//! signature names only the implemented families runs against it; one that
//! names more does not compile against it, which is the port's point.

use quantick_control::wire::{ActorContext, ActorKind};
use quantick_feed as feed;
use tokio::sync::mpsc;

use crate::config::{AppConfig, FeedConfig, ProviderKind};
use crate::style::ChartStyle;
use crate::tab::Tab;
use crate::timezone::TzOffset;
use crate::toolrail::{ToolRail, ToolRailExt as _};

use super::super::super::arrangement_host::ArrangementHost;
use super::super::{
    Alerts, ChromeDrawn, ChromePort, ChromeReads, HealthPort, HealthReads, TabReads, TabsMut,
    TabsMutPort, TabsPort,
};

/// The feed and symbol the fake's one tab shows.
pub(crate) const FAKE_FEED_ID: &str = "binance";
pub(crate) const FAKE_SYMBOL: &str = "TESTUSDT";

/// A window with one tab and nothing drawn, whose lanes record what the
/// handler asked for.
pub(crate) struct FakeWindow {
    tabs: ArrangementHost,
    config: AppConfig,
    footprint_config: crate::footprint_config::FootprintConfig,
    presets: crate::drawings::presets::PresetStore,
    style: ChartStyle,
    tool_rail: ToolRail,
    drawing_chrome: crate::surfaces::drawing_chrome::DrawingChromeSurface,
    health: super::super::super::health::HealthCounters,
    history: quantick_session::HistorySettings,
    /// The assistant's popup lane, read back by the test.
    /// The popup and the acknowledgement toast, read back by the test.
    pub(crate) surfaces: crate::surfaces::Surfaces,
    audio: super::super::super::replay_and_history::AlertState,
}

impl FakeWindow {
    pub(crate) fn new() -> Self {
        let (_events_tx, events) = mpsc::channel(8);
        let (_book_tx, book_events) = mpsc::channel(8);
        let (commands, _commands_rx) = mpsc::channel(8);
        let tab = Tab::new(
            0,
            FAKE_FEED_ID.to_owned(),
            FAKE_SYMBOL.to_owned(),
            crate::state::BarSpec::Tick(50),
            quantick_feed::FeedHandle {
                events,
                book_events,
                notices: feed::silent_notices(),
                capabilities: feed::fixed_capabilities(ProviderKind::Binance.capabilities()),
                latency: feed::unsplit_latency(),
                commands,
                replay: None,
            },
            crate::scratch::thread_dir("fake-window"),
        );
        let scratch = crate::scratch::thread_dir("fake-window-presets");
        Self {
            tabs: ArrangementHost::new(
                quantick_workspace::lifetime::WorkspaceId(0),
                quantick_workspace::arrangement::TabId(1),
                tab,
            ),
            config: AppConfig {
                default_feed: FAKE_FEED_ID.to_owned(),
                default_symbol: FAKE_SYMBOL.to_owned(),
                feeds: vec![FeedConfig {
                    id: FAKE_FEED_ID.to_owned(),
                    name: "Binance".to_owned(),
                    provider: ProviderKind::Binance,
                    symbols: vec![FAKE_SYMBOL.to_owned()],
                    bubble_preset: None,
                    symbol_bubble_presets: Default::default(),
                    asset_families: Vec::new(),
                    asset_aliases: Default::default(),
                    symbol_asset_modes: Default::default(),
                    symbol_widgets: Default::default(),
                    symbol_costs: Default::default(),
                    symbol_icons: Default::default(),
                    contract_rolls: Default::default(),
                    default_layout: None,
                    default_bars: None,
                    record_deals: false,
                    short_name: None,
                    sync: Default::default(),
                    idle_timeout_secs: 30,
                }],
                broker: Default::default(),
                metatrader: Default::default(),
                paper: Default::default(),
                deals: Default::default(),
                history: Default::default(),
            },
            footprint_config: crate::footprint_config::FootprintConfig::default(),
            presets: crate::drawings::presets::PresetStore::load_from(
                scratch.join("drawing-presets.toml"),
            ),
            style: ChartStyle::default(),
            tool_rail: ToolRail::new_rail(),
            drawing_chrome: crate::surfaces::drawing_chrome::new_owner(),
            health: super::super::super::health::HealthCounters::new(),
            history: quantick_session::HistorySettings {
                progressive_history: true,
                history_reach: Default::default(),
                history_reach_span_minutes: 60,
                venue_lead_in: false,
            },
            surfaces: Default::default(),
            audio: super::super::super::replay_and_history::AlertState {
                alerts: Box::new(FakeSpeaker),
                alert_failure: None,
            },
        }
    }

    /// The fake assistant every handler test acts as.
    pub(crate) fn assistant() -> ActorContext {
        use quantick_control::id::{ConnectionId, PrincipalId, RequestId};
        ActorContext {
            actor_kind: ActorKind::Agent,
            principal_id: PrincipalId::from_bytes(
                [1; quantick_control::limits::CONTROL_RUNTIME_ID_BYTES],
            ),
            client_name: "fake assistant".to_owned(),
            connection_id: ConnectionId::from_bytes(
                [2; quantick_control::limits::CONTROL_RUNTIME_ID_BYTES],
            ),
            request_id: RequestId::new("fake-1").expect("a literal request id is valid"),
            reason: None,
            requested_at_unix_ms: 0,
        }
    }
}

impl TabsPort for FakeWindow {
    fn tab_reads(&self) -> TabReads<'_> {
        TabReads::new(
            &self.tabs,
            &self.config,
            &self.footprint_config,
            &self.presets,
        )
    }
}

impl TabsMutPort for FakeWindow {
    fn describe_owners(&mut self) -> (&mut crate::surfaces::Surfaces, &mut ArrangementHost) {
        (&mut self.surfaces, &mut self.tabs)
    }

    fn tabs_mut(&mut self) -> TabsMut<'_> {
        TabsMut::new(
            &mut self.tabs,
            &self.config,
            &mut self.history.history_reach,
        )
    }
}

/// The window's port as `ControlWindow` lends it: one command through the
/// conversation's dispatch.
impl quantick_control_handlers::strategy_describe::StrategyDescribeHost for FakeWindow {
    fn describe(
        &mut self,
        command: quantick_ui_model::strategy_describe::Command,
    ) -> Result<
        quantick_control_handlers::strategy_describe::Status,
        quantick_control::error::ControlError,
    > {
        let intent = quantick_ui_model::strategy_describe::Intent::Command(command);
        let wiring = super::super::super::strategy_describe_wiring::dispatch;
        wiring(&mut self.surfaces, &mut self.tabs, intent).map(Into::into)
    }
}

impl quantick_control_handlers::market_windows::NativeWindowHost for FakeWindow {}
impl quantick_control_handlers::home_tab::HomeTabHost for FakeWindow {}
impl quantick_control_handlers::market_palette::MarketPaletteOwners for FakeWindow {}
impl quantick_control_handlers::widgets::WidgetHost for FakeWindow {}
impl quantick_control_handlers::desk::DeskHost for FakeWindow {}
impl quantick_control_handlers::workspace_book::WorkspaceBookHost for FakeWindow {}
impl quantick_control_handlers::canvas::CanvasHost for FakeWindow {}

impl ChromePort for FakeWindow {
    fn chrome_reads(&self) -> ChromeReads<'_> {
        ChromeReads::new(
            &self.tabs,
            &self.style,
            &self.tool_rail,
            &self.surfaces.dock.model_state,
            TzOffset::default(),
            &self.drawing_chrome,
            ChromeDrawn::default(),
        )
    }
}

impl HealthPort for FakeWindow {
    fn health_reads(&self) -> HealthReads<'_> {
        HealthReads::new(false, &self.health, &self.history)
    }
}

impl quantick_control_handlers::notify::AttentionHost for FakeWindow {
    fn attention(&mut self) -> Box<dyn quantick_control_handlers::notify::Attention + '_> {
        Box::new(Alerts::new(&mut self.surfaces, &mut self.audio))
    }
}

/// A speaker that always plays.
struct FakeSpeaker;

impl crate::audio::AlertSink for FakeSpeaker {
    fn play(&mut self, _cues: &[crate::audio::Cue]) -> Result<(), &'static str> {
        Ok(())
    }
}

impl quantick_control_handlers::drawing_magnet::RailMagnetPort for FakeWindow {
    fn switch_rail_magnet(&mut self, _on: bool) -> bool {
        false
    }
}
