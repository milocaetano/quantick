//! Feed, market-data capability, status, and provenance snapshot over the tab arrangement.

use quantick_control::wire::WireU64;
use quantick_control_handlers::chart::tab_pane::tab_provenance;
use quantick_control_handlers::feed_source::{
    FeedCapabilitiesSnapshot, FeedNoticeSnapshot, FeedSnapshot, FeedStallSnapshot, FeedTabSnapshot,
    choices,
};
use quantick_session::tab::Tab;
use quantick_session::tab_shell::TabShell;
use quantick_stores::config::AppConfig;
use quantick_workspace::arrangement::Arrangement;

/// Build the control-plane feed snapshot from the tab arrangement and config.
pub fn snapshot<S: TabShell>(
    tabs: &Arrangement<Tab<S>>,
    config: &AppConfig,
    now_ms: Option<i64>,
) -> FeedSnapshot {
    FeedSnapshot {
        sources: choices(config),
        tabs: tabs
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
                    provenance: tab_provenance(tab, config),
                    history_trade_count: WireU64::count(tab.core.history_trades),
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
                    older_candles: Some(tab.older_candles(capabilities).word().to_owned()),
                    live_trade_count: WireU64::new(tab.link.live_trades),
                    latest_trade_unix_ms: tab.link.latest_trade_ms,
                    latest_arrival_latency_ms: tab.link.trade_arrival_ms(),
                    tape_age_ms: now_ms.and_then(|now| tab.tape_age_at(now)),
                    stall: now_ms
                        .and_then(|now| tab.stall_at(config, now))
                        .map(|stall| FeedStallSnapshot::new(stall.primary, stall.needs_attention)),
                    tape_gaps: tab.link.seams.gaps().iter().map(Into::into).collect(),
                    tape_backfill: tab.link.feed_integrity.last_refill.map(Into::into),
                    deal_recording: tab
                        .deal_recording_view()
                        .as_ref()
                        .map(quantick_control_handlers::deal_recording::snapshot),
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
