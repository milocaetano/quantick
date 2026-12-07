//! Feed, market-data capability, status, and provenance snapshot.

use crate::app::TabsPort;
use quantick_control::{
    id::{ModuleId, SnapshotScopeId},
    registry::ModuleDescriptor,
    wire::WireU64,
};
use quantick_control_handlers::feed_source::*;
use quantick_control_handlers::wire::recovery::{FEED_SCOPE_ID, RECOVERY_MODULE_ID};

use super::registry::{CaptureContext, ProjectionRegistry, ProjectionRegistryError};

pub(crate) fn register(registry: &mut ProjectionRegistry) -> Result<(), ProjectionRegistryError> {
    let module_id = ModuleId::new(RECOVERY_MODULE_ID).expect("static module ID is valid");
    registry.register_module(
        ModuleDescriptor {
            id: module_id.clone(),
            title: "Feed".to_owned(),
            description: "Feed connection, capabilities, and market-data provenance.".to_owned(),
        },
        revision,
    )?;
    registry.register_scope(
        SnapshotScopeId::new(FEED_SCOPE_ID).expect("static scope ID is valid"),
        module_id,
        SCHEMA_VERSION,
        "Feed status",
        "Reports the selected and active markets, source health, capabilities, and provenance.",
        &["observe", "observe.market"],
        project,
    )
}

fn revision<P: TabsPort + ?Sized>(app: &P) -> FeedSnapshot {
    snapshot(app, None)
}

fn project<P: TabsPort + ?Sized>(app: &P, context: CaptureContext) -> FeedSnapshot {
    snapshot(app, Some(context.captured_at_unix_ms))
}

/// Where a tab's prices, volumes and aggressor sides come from, in the one
/// vocabulary every scope uses. The feed scope reports it per tab and the
/// chart scope stamps it on every bar; both call this, so the two can never
/// disagree about the same tab.
pub(crate) fn market_data_provenance(
    tab: &crate::tab::Tab,
    config: &crate::config::AppConfig,
) -> MarketDataProvenance {
    let side = SideOrigin::of(config, &tab.core.active.0, tab.link.recording_header());
    quantick_control_handlers::feed_source::market_data_provenance(
        tab.capabilities(config).traded_volume,
        &side,
    )
}

fn snapshot<P: TabsPort + ?Sized>(app: &P, now_ms: Option<i64>) -> FeedSnapshot {
    let config = app.tab_reads().config();
    FeedSnapshot {
        sources: choices(config),
        tabs: app
            .tab_reads()
            .tabs()
            .iter_with_ids()
            .map(|(tab_id, tab)| {
                let capabilities = tab.capabilities(config);
                let replay = tab.link.replay.is_some();
                FeedTabSnapshot {
                    tab_id: WireU64::new(tab_id),
                    requested_feed_id: tab.core.feed_id.clone(),
                    requested_symbol: tab.core.symbol.clone(),
                    active_feed_id: tab.core.active.0.clone(),
                    active_symbol: tab.core.active.1.clone(),
                    feed_display_name: tab.core.feed_display_name(config).to_owned(),
                    source_mode: if replay { "replay" } else { "live" }.to_owned(),
                    connection_state: tab.link.feed_connection.word().to_owned(),
                    notice: FeedNoticeSnapshot::from_summary(tab.link.notice.summary())
                        .with_unlisted(tab.link.notice.unlisted_symbol(), tab.link.roll_offer())
                        .with_rolled_from(tab.link.rolled.as_ref().map(|r| r.from.as_str())),
                    capabilities: FeedCapabilitiesSnapshot::from(capabilities),
                    provenance: market_data_provenance(tab, config),
                    history_trade_count: WireU64::new(
                        u64::try_from(tab.core.history_trades).unwrap_or(u64::MAX),
                    ),
                    history_reach_running: tab.core.session.history_reach_running(),
                    feed_generation: WireU64::new(tab.link.feed_generation()),
                    opening_slices_remaining: tab
                        .core
                        .session
                        .opening_slices_remaining()
                        .map(WireU64::new),
                    history_reach_note: tab.core.session.history_note().map(str::to_owned),
                    history_load: Some(quantick_control_handlers::history::snapshot(
                        tab.core.session.history_status(),
                        tab.core.session.main_history_reach(),
                    )),
                    live_trade_count: WireU64::new(tab.link.live_trades),
                    latest_trade_unix_ms: tab.link.latest_trade_ms,
                    latest_arrival_latency_ms: tab.link.trade_arrival_ms(),
                    tape_age_ms: now_ms.and_then(|now| tab.tape_age_at(now)),
                    stall: now_ms
                        .and_then(|now| tab.stall_at(config, now))
                        .map(|stall| FeedStallSnapshot {
                            primary_recovery: stall.primary.wire_name().to_owned(),
                            needs_attention: stall.needs_attention,
                            text_availability: "redacted_pending_attention_scope".to_owned(),
                        }),
                    tape_gaps: tab
                        .link
                        .seams
                        .gaps()
                        .iter()
                        .map(|gap| FeedGapSnapshot {
                            from_unix_ms: gap.from_ms,
                            to_unix_ms: gap.to_ms,
                            duration_ms: gap.duration_ms(),
                        })
                        .collect(),
                    tape_backfill: tab.link.feed_integrity.last_refill.map(Into::into),
                    deal_recording: tab
                        .deal_recording_view()
                        .as_ref()
                        .map(super::deal_recording::snapshot),
                    connection: Some(quantick_control_handlers::connection::snapshot(
                        &tab.core.connection,
                        tab.paper.trade_gate(),
                        now_ms,
                    )),
                }
            })
            .collect(),
    }
}

/// The feed projection driven through the tabs family of a fake window.
#[cfg(test)]
mod port_tests {
    use super::*;
    use crate::app::control_host::tests::fake::{FAKE_FEED_ID, FAKE_SYMBOL, FakeWindow};

    #[test]
    fn the_feed_projection_names_the_fake_tabs_market() {
        let snapshot = snapshot(&FakeWindow::new(), None);
        assert_eq!(snapshot.tabs.len(), 1);
        assert_eq!(snapshot.tabs[0].requested_feed_id, FAKE_FEED_ID);
        assert_eq!(snapshot.tabs[0].requested_symbol, FAKE_SYMBOL);
    }
}
