//! One frame's drain of a tab's feed: each event that reached the tab routed
//! to the owner that takes it, then a bounded share of the depth events.
//!
//! Contract: the window lends its tab as [`DrainOwners`] — the headless state
//! as disjoint borrows ([`DrainParts`]) plus one method per effect only the
//! window can carry out: the alert observer, the loading overlay, the session
//! bus, the paper account and the ordinary live-print path. Every routing
//! decision is made here, once: a resumed session's window through the
//! timeline seams, the run's own reply passing under the floor, history
//! seeding the paper mark and never filling, the refill budget per frame and
//! one arrival time per drain. Told the time, never reading it.

use std::sync::Arc;

use quantick_chart::history_publication::HISTORY_WORKER_TRADES;
use quantick_chart_interaction::source_drain_plan::SourceDrainStage;
use quantick_engine::{DealSample, Trade};
use quantick_sources::day_reference::VenueQuote;
use quantick_sources::feed_event::{FeedEvent, FeedIntegrity, REFILL_PRINTS_PER_DRAIN};
use quantick_sources::link_port::Pull;
use quantick_sources::seams::TimelineSeams;

use super::TabCore;
use crate::Act;
use crate::pane_stack::{PaneStackMut, StackPane};

/// Why the drain tells the alert observer its readings start over.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DrainReset {
    /// History arrived and the bars are being rebuilt from it.
    Hydration,
    /// The source rewound (a replay seek): the chart restarts empty.
    ReplaySeek,
}

/// The tab's headless state for one step, as disjoint borrows.
pub struct DrainParts<'a, P, D> {
    pub core: &'a mut TabCore<D>,
    /// The resume floor and the remembered gaps.
    pub seams: &'a mut TimelineSeams,
    pub integrity: &'a mut FeedIntegrity,
    pub quote: &'a mut VenueQuote,
    /// Market time of the newest print the chart holds.
    pub latest_trade_ms: &'a mut Option<i64>,
    pub stack: PaneStackMut<'a, P>,
}

/// The tab the drain walks: reads and effects only, no decisions.
pub trait DrainOwners {
    type Pane: StackPane;
    /// The drawing key the tab's strategies ride.
    type Drawing: Copy + PartialEq;
    /// One depth event, as the window's book takes it.
    type Depth;
    /// The headless state, lent for one step.
    fn parts(&mut self) -> DrainParts<'_, Self::Pane, Self::Drawing>;
    /// The next feed event for the tab's market, if one is waiting.
    fn next_event(&mut self) -> Option<FeedEvent>;
    /// Tell the alert observer its readings start over.
    fn hydration_reset(&mut self, reset: DrainReset);
    /// One pending older-history load was answered.
    fn end_history_loading(&mut self);
    /// Hand the session bus `act` and carry out what it decides.
    fn act(&mut self, act: Act<'_>);
    /// The ordinary live path for one print, observed at `received_at_ms`.
    fn live_trade(&mut self, trade: &Trade, received_at_ms: i64);
    /// Point the paper account at the tab's market before any print lands.
    fn paper_set_symbol(&mut self);
    /// Move the paper mark to `trade` without filling against it.
    fn paper_seed(&mut self, trade: &Trade);
    fn observe_deal_counter(&mut self, sample: DealSample);
    fn tick_deal_recording(&mut self);
    /// Rebuild from an empty chart, as a source rewind asks.
    fn reset_market_state(&mut self);
    /// A pane's history rebuild failed: both history waits come down.
    fn history_rebuild_failed(&mut self);
    /// Whether a history rebuild is in progress, as the loading overlay shows it.
    fn history_rebuilding(&mut self, rebuilding: bool);
    fn next_depth(&mut self) -> Pull<Self::Depth>;
    fn apply_depth(&mut self, event: Self::Depth, received_at_ms: i64);
    /// Whether the book is being recorded.
    fn capturing_depth(&self) -> bool;
    /// Whether a closed depth channel was already reported.
    fn depth_closed_reported(&mut self) -> &mut bool;
}

/// Walk one frame's source drain in `stages` order. Production passes the
/// validated plan; a test may pass another order to expose what it breaks.
pub fn drain_source<O: DrainOwners>(
    owners: &mut O,
    tab_id: u64,
    stages: impl IntoIterator<Item = SourceDrainStage>,
    now_ms: i64,
) {
    let mut live = false;
    for stage in stages {
        match stage {
            // Before ingress: the first new print belongs to this market.
            SourceDrainStage::PrepareSymbol => owners.paper_set_symbol(),
            SourceDrainStage::ReceiveAvailable => {
                live = receive_available(owners, tab_id, now_ms);
                publish_history(owners);
            }
            // Additional final publication; event handlers retain their own sends.
            SourceDrainStage::PublishLatestPartial if live => {
                for pane in owners.parts().stack.panes_mut() {
                    pane.core_mut().publish_partial();
                }
            }
            SourceDrainStage::PublishLatestPartial => {}
            SourceDrainStage::LandGap => {
                let DrainParts {
                    core, seams, stack, ..
                } = owners.parts();
                let bars = stack.flow.core().series.state.bars();
                let open_at = |index: usize| bars[index].open_time;
                seams.land_demo(bars.len(), open_at, &core.feed_id, &core.symbol);
            }
            // Empty panes retain debt; populated panes use this drain's bars.
            SourceDrainStage::SettleReanchors => {
                for pane in owners.parts().stack.panes_mut() {
                    pane.core_mut().settle_pending_reanchor();
                }
            }
            SourceDrainStage::TickDealRecording => owners.tick_deal_recording(),
        }
    }
}

/// Route every waiting event; answers whether a print reached the panes, so
/// the caller publishes one final partial. Every live print arrived at `now_ms`.
fn receive_available<O: DrainOwners>(owners: &mut O, tab_id: u64, now_ms: i64) -> bool {
    let (mut live, mut refilled) = (false, 0);
    // Venue candles landing before the first print meet it at the seam.
    let printless = oldest_print_ms(owners).is_none();
    while let Some(event) = owners.next_event() {
        // A gap marked by the last event reaches the bars this one closes.
        share_gaps(owners);
        match event {
            FeedEvent::Backfilled(trades) => {
                owners.hydration_reset(DrainReset::Hydration);
                owners.end_history_loading();
                // A session that resumed onto a kept timeline opens by
                // replaying its recent window, which the chart already
                // holds. Whatever is genuinely newer is forwarded as live,
                // in order, exactly as the feed does inside one session.
                if owners.parts().seams.armed() {
                    live |= ingest_resumed(owners, &trades);
                    continue;
                }
                let DrainParts { core, quote, .. } = owners.parts();
                core.history_trades += trades.len();
                observe_prints(quote, &trades);
                // History only seeds the simulator's mark — filling
                // against the past would be look-ahead.
                if let Some(last) = trades.last() {
                    owners.paper_seed(last);
                }
                // One tape, every pane: the split multiplies views of the
                // market, never the stream behind them.
                for pane in owners.parts().stack.panes_mut() {
                    pane.core_mut().ingest_backfill(&trades);
                }
            }
            FeedEvent::HistoryPrepended(trades) => {
                owners.hydration_reset(DrainReset::Hydration);
                // The reply — even an empty one — answers exactly one
                // pending load; the indicator survives until the last one.
                // The MetaTrader bridge delivers its recovery window on
                // this event rather than as backfill, so a resumed session
                // is filtered here too. Prepending it would put a block the
                // chart already holds in front of the bars it duplicates.
                // The run's own reply is not that window: it takes the
                // ordinary path below, judged on what it brought.
                let oldest_ms = oldest_print_ms(owners);
                let parts = owners.parts();
                if parts.seams.armed() && !parts.core.session.answers_run(&trades, oldest_ms) {
                    if !parts.core.session.awaiting_reply() {
                        owners.end_history_loading();
                    }
                    live |= ingest_resumed(owners, &trades);
                    continue;
                }
                parts.core.history_trades += trades.len();
                owners.end_history_loading();
                // The run judges the raw page first, so its next request
                // is out while this one is still being rebuilt; while it
                // runs the panes hold every page and rebuild once.
                owners.act(Act::HistoryPage(&trades));
                let running = owners.parts().core.session.history_reach_running();
                let defer = running || defer_history(owners, trades.len());
                prepend_history(owners, trades, defer);
            }
            FeedEvent::OpeningPrepended { trades, remaining } => {
                owners.hydration_reset(DrainReset::Hydration);
                // What is left of the fill, so the chart and an operator
                // reading the control plane can both say how much of the
                // session is still arriving. Cleared at zero: the field
                // means "a fill is running", and a stale count would keep
                // saying so after the last slice landed.
                owners.act(Act::OpeningFill(remaining));
                // The rest of the opening session, drawn but not counted:
                // the loading indicator a press raised stays up, and the
                // campaign that press started is not handed a page it did
                // not fetch.
                if owners.parts().seams.armed() {
                    live |= ingest_resumed(owners, &trades);
                    continue;
                }
                owners.parts().core.history_trades += trades.len();
                let defer = defer_history(owners, trades.len());
                prepend_history(owners, trades, defer);
            }
            FeedEvent::Live(trade) => {
                if owners.parts().seams.armed() {
                    live |= ingest_resumed(owners, std::slice::from_ref(&trade));
                    continue;
                }
                owners.live_trade(&trade, now_ms);
                live = true;
            }
            FeedEvent::LiveBatch(trades) if !trades.is_empty() => {
                if owners.parts().seams.armed() {
                    live |= ingest_resumed(owners, &trades);
                    continue;
                }
                for trade in &trades {
                    owners.live_trade(trade, now_ms);
                }
                live = true;
            }
            FeedEvent::LiveBatch(_) => {}
            FeedEvent::Continuity(event) => {
                let parts = owners.parts();
                parts.integrity.observe(event);
                if let Some(gap) = event.gap {
                    (parts.seams).retain(gap, &parts.core.feed_id, &parts.core.symbol);
                }
            }
            FeedEvent::DealCounter(sample) => owners.observe_deal_counter(sample),
            FeedEvent::DayReference(day) => owners.parts().quote.hold_day(day),
            FeedEvent::PriceDecimals(digits) => owners.parts().quote.decimals = Some(digits),
            FeedEvent::VenueLast { price, at_ms } => owners.parts().quote.hold_last(price, at_ms),
            FeedEvent::RefillStatus(fill) => owners.parts().integrity.last_refill = Some(fill),
            FeedEvent::Refilled(trades) => {
                owners.hydration_reset(DrainReset::Hydration);
                owners.parts().seams.disarm(); // the feed owns the seam
                live |= ingest_unheard(owners, &trades, false);
                refilled += trades.len();
                if refilled >= REFILL_PRINTS_PER_DRAIN {
                    break; // the rest waits, in order, for the next frame
                }
            }
            FeedEvent::Reset => {
                owners.hydration_reset(DrainReset::ReplaySeek);
                owners.reset_market_state();
            }
            FeedEvent::OhlcvHistory {
                interval_ms,
                bars,
                slice,
            } => {
                let quote = owners.parts().quote;
                for bar in &bars {
                    for price in [bar.open, bar.high, bar.low, bar.close] {
                        quote.observe_price(price);
                    }
                }
                owners.act(Act::CandleReply {
                    tab_id,
                    interval_ms,
                    bars,
                    slice,
                });
            }
        }
    }
    share_gaps(owners);
    if printless
        && oldest_print_ms(owners).is_some()
        && owners.parts().core.session.holds_venue_candles()
    {
        owners.act(Act::Refold);
    }
    live
}

/// Install whatever history rebuild finished since the last frame: every
/// pane prepared first; a failure tells the window and the session and
/// installs nothing; otherwise each pane installs only once every pane is
/// ready, and the venue prefix refolds once if anything changed.
fn publish_history<O: DrainOwners>(owners: &mut O) {
    let mut ready = true;
    for pane in owners.parts().stack.panes_mut() {
        ready &= pane.core_mut().prepare_history();
    }
    let stack = owners.parts().stack;
    if (stack.read().panes()).any(|(pane, _)| pane.core().history_failed()) {
        owners.history_rebuild_failed();
        owners.act(Act::RebuildFailed);
        return;
    }
    let (mut changed, mut pending) = (false, false);
    let parts = owners.parts();
    for pane in parts.stack.panes_mut() {
        let pane = pane.core_mut();
        if ready {
            changed |= pane.install_history();
        }
        pending |= pane.history_pending();
    }
    // Pages held for a run in flight are not a rebuild yet.
    let running = parts.core.session.history_reach_running();
    owners.history_rebuilding(pending && !running);
    if changed {
        owners.act(Act::Refold);
    }
}

/// Market time of the oldest print on the flow pane's tape; `None` while
/// the tape is empty.
fn oldest_print_ms<O: DrainOwners>(owners: &mut O) -> Option<i64> {
    let parts = owners.parts();
    let first = parts.stack.flow.core().series.state.trades().first();
    first.map(|trade| trade.timestamp_ms)
}

/// Whether a history page waits for the worker rather than recutting now.
fn defer_history<O: DrainOwners>(owners: &mut O, count: usize) -> bool {
    let parts = owners.parts();
    parts.stack.read().panes().any(|(pane, _)| {
        let pane = pane.core();
        pane.history_pending() || pane.series.state.trades().len() + count > HISTORY_WORKER_TRADES
    })
}

/// Count the decimals of prints that arrived as history; a live print's are
/// counted where the feed state books it.
fn observe_prints(quote: &mut VenueQuote, trades: &[Trade]) {
    for trade in trades {
        quote.observe_price(trade.price);
    }
}

/// Hand older `trades` to every pane; refold the venue prefix at once unless
/// a pane holds them for a rebuild.
fn prepend_history<O: DrainOwners>(owners: &mut O, trades: Vec<Trade>, defer: bool) {
    observe_prints(owners.parts().quote, &trades);
    let trades = Arc::new(trades);
    let mut pending = false;
    // Each pane cuts the older trades into its own bars, so each shifts its
    // own anchors by its own count.
    for pane in owners.parts().stack.panes_mut() {
        pending |= pane.core_mut().receive_history(Arc::clone(&trades), defer);
    }
    // The first engine bar just moved backwards in time, and the prefix was
    // trimmed against where it used to be: a venue candle now covering a
    // re-cut minute has to go.
    if !pending {
        owners.act(Act::Refold);
    }
}

/// Take in a batch from a session that resumed onto a kept timeline, keeping
/// only what the chart has not already seen ([`TimelineSeams::resume`]).
///
/// The prints that survive reach the bars, the tape and the simulator's
/// *mark*, and nothing else — no fill, no strategy, no arrival-latency
/// reading. They are history: the market made them while nobody was
/// listening. Run through the live path they would fill a resting limit at a
/// price the trader could never have been filled at, fire a strategy on a bar
/// that is already over, and report the outage as this feed's delay.
/// `Backfilled` states the same rule in its own words — history only seeds
/// the mark — and this is the other place history arrives.
///
/// Returns whether anything was ingested, so the caller's live flag means the
/// same thing on this path as on the ordinary one.
fn ingest_resumed<O: DrainOwners>(owners: &mut O, trades: &[Trade]) -> bool {
    let DrainParts { core, seams, .. } = owners.parts();
    let fresh = seams.resume(trades, &core.feed_id, &core.symbol);
    share_gaps(owners);
    ingest_unheard(owners, fresh, true)
}

/// Hand every pane's chart the gaps the seams remember, so the bars it cuts
/// for scripts say whether a gap touches them. A gap can arrive after the
/// bars it touches, as a backfill's does, so a change replays the
/// indicators; gaps change only at a reconnect or a loss.
fn share_gaps<O: DrainOwners>(owners: &mut O) {
    let DrainParts { seams, stack, .. } = owners.parts();
    let gaps = || (seams.gaps().iter()).map(|gap| (gap.from_ms, gap.to_ms));
    let whole_from = seams.whole_from_ms();
    for pane in stack.panes_mut() {
        let core = pane.core_mut();
        let held = core.series.state.print_ranges();
        if held.gaps().iter().copied().eq(gaps()) && held.whole_from_ms() == whole_from {
            continue;
        }
        let noted: Vec<_> = gaps().collect();
        core.series
            .state
            .print_ranges_mut()
            .note_gaps(&noted, whole_from);
        core.apply_series_effects([crate::series::SeriesEffect::ReplayIndicators]);
    }
}

/// Prints made while nobody listened, a resumed window or a refilled hole:
/// the live path's bars, tape and indicators, and the paper mark only (see
/// [`ingest_resumed`]). Without `to_strategies` the bars they close only warm
/// script strategies.
fn ingest_unheard<O: DrainOwners>(owners: &mut O, trades: &[Trade], to_strategies: bool) -> bool {
    let Some(last) = trades.last() else {
        return false;
    };
    let DrainParts {
        core,
        latest_trade_ms,
        quote,
        stack,
        ..
    } = owners.parts();
    observe_prints(quote, trades);
    core.history_trades += trades.len();
    *latest_trade_ms = Some(last.timestamp_ms);
    let strategies = &mut core.market.strategies;
    for pane in stack.panes_mut() {
        let pane = pane.core_mut();
        for trade in trades {
            pane.ingest_live_trade_observed(trade, &mut |pane, bar, poc, slot| {
                strategies.queue_closed(pane.id, bar, poc, slot, to_strategies);
            });
        }
    }
    owners.paper_seed(last);
    true
}

/// Drain at most `budget` depth events. One frame's burst shares one
/// observation time, and a closed channel is reported once while recording.
pub fn drain_book<O: DrainOwners>(owners: &mut O, budget: usize, now_ms: i64) {
    for _ in 0..budget {
        match owners.next_depth() {
            Pull::Item(event) => owners.apply_depth(event, now_ms),
            Pull::Empty => break,
            Pull::Closed => {
                if owners.capturing_depth()
                    && !std::mem::replace(owners.depth_closed_reported(), true)
                {
                    tracing::warn!(
                        target: "quantick::app",
                        schema_version = 1_u8,
                        event_code = "HEATMAP_EVENT_CHANNEL_CLOSED",
                        symbol = owners.parts().core.symbol.as_str(),
                        action = "retain_last_book_and_wait_for_feed_switch",
                        "depth event channel closed"
                    );
                }
                break;
            }
        }
    }
}

#[cfg(test)]
#[path = "drain_tests.rs"]
mod tests;
