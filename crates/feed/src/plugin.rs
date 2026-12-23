//! Feed-host adapter for out-of-process provider plugins (`ProviderKind::Plugin`).
//!
//! **Owner & contract:** Bridges [`quantick_feed_plugin::PluginSessionHub`] to
//! the provider-agnostic [`FeedHandle`] port. Maintains a process-wide
//! registry of active hubs keyed by `plugin_id` so multiple chart tabs for the
//! same plugin (e.g. `"cedro-crystal"`) multiplex onto **one** supervised
//! plugin process, and automatically shuts it down when the last tab closes.

use crate::invariant::Invariant;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use quantick_feed_plugin::{
    PluginError, PluginManifest, PluginNotice, PluginSessionHub, PluginSubscription, REFUSED_HOLD,
    SubscriberCommand, held_step, seconds_left,
};
use quantick_sources::feed_event::FeedEvent;
use tokio::runtime::{Builder, Runtime};
use tokio::sync::{Mutex as AsyncMutex, mpsc, watch};

use crate::{
    FeedCommand, FeedHandle, fixed_capabilities, initial_backfill_target, unsplit_latency,
};
use quantick_sources::config::ProviderKind;
use quantick_sources::feed_event::FeedNotice;

/// A plugin's hub, or how its last start failed.
#[derive(Default)]
struct Slot {
    hub: Option<PluginSessionHub>,
    failed: Option<(Instant, String)>,
}

type HubSlot = Arc<AsyncMutex<Slot>>;

/// Shared tokio runtime hosting supervised provider plugin hubs and their
/// `FeedHandle` bridge tasks.
fn plugin_runtime() -> &'static Runtime {
    static RUNTIME: OnceLock<Runtime> = OnceLock::new();
    RUNTIME.get_or_init(|| {
        Builder::new_multi_thread()
            .worker_threads(2)
            .thread_name("quantick-plugin-host")
            .enable_all()
            .build()
            .invariant("build plugin host tokio runtime")
    })
}

/// Process-wide registry of active plugin session hubs keyed by `plugin_id`.
fn hub_slot_for(plugin_id: &str) -> HubSlot {
    static REGISTRY: OnceLock<Mutex<BTreeMap<String, HubSlot>>> = OnceLock::new();
    let map = REGISTRY.get_or_init(|| Mutex::new(BTreeMap::new()));
    let mut guard = map.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    guard.entry(plugin_id.to_string()).or_default().clone()
}

/// Process-wide table of installed & enabled plugin manifests keyed by
/// `plugin_id`.
fn installed_plugins() -> &'static Mutex<BTreeMap<String, (PluginManifest, PathBuf)>> {
    static INSTALLED: OnceLock<Mutex<BTreeMap<String, (PluginManifest, PathBuf)>>> =
        OnceLock::new();
    INSTALLED.get_or_init(|| Mutex::new(BTreeMap::new()))
}

/// Register the process's installed & enabled provider plugins so
/// [`spawn_registered`] can resolve a `plugin_id` to its manifest and install
/// directory.
pub fn configure_installed_plugins(plugins: impl IntoIterator<Item = (PluginManifest, PathBuf)>) {
    let mut guard = installed_plugins()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    guard.clear();
    for (manifest, install_dir) in plugins {
        guard.insert(manifest.id.clone(), (manifest, install_dir));
    }
}

/// Spawn a live [`FeedHandle`] for `symbol` backed by the registered plugin
/// `plugin_id`, falling back to [`spawn_unconfigured`] when not registered.
#[must_use]
pub fn spawn_registered(plugin_id: &str, symbol: &str) -> FeedHandle {
    let found = {
        let guard = installed_plugins()
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        guard.get(plugin_id).cloned()
    };
    match found {
        Some((manifest, install_dir)) => spawn(plugin_id, symbol, &manifest, &install_dir),
        None => spawn_unconfigured(plugin_id, symbol),
    }
}

/// Spawn a live [`FeedHandle`] for `symbol` backed by the installed plugin
/// `manifest` in `install_dir`.
///
/// Multiple calls with the same `plugin_id` reuse a single running
/// [`PluginSessionHub`] (and single child process) until the last tab closes.
#[must_use]
pub fn spawn(
    plugin_id: &str,
    symbol: &str,
    manifest: &PluginManifest,
    install_dir: &Path,
) -> FeedHandle {
    let (events_tx, events) = mpsc::channel(2048);
    let (book_tx, book_events) = mpsc::channel(quantick_feed_plugin::BOOK_EVENT_CHANNEL_CAPACITY);
    let (notices_tx, notices) = mpsc::channel(32);
    let (caps_tx, capabilities) = watch::channel(ProviderKind::Plugin.capabilities());
    let (commands, commands_rx) = mpsc::channel(64);

    let _ = notices_tx.try_send(FeedNotice::working(format!(
        "starting plugin {}",
        manifest.name
    )));

    let slot = hub_slot_for(plugin_id);
    let manifest_owned = manifest.clone();
    let install_dir_owned = install_dir.to_path_buf();
    let symbol_owned = symbol.to_string();
    let backfill = initial_backfill_target();
    let asked_at = Instant::now();

    plugin_runtime().spawn(async move {
        let start = PluginSessionHub::spawn_process(&manifest_owned, &install_dir_owned);
        let asked = (asked_at, REFUSED_HOLD);
        let subscription = match join(&slot, asked, &symbol_owned, backfill, start).await {
            Ok(subscription) => subscription,
            Err(refusal) => {
                let headline = format!("Plugin '{}' is not running", manifest_owned.name);
                refusal.tell(headline, &notices_tx).await;
                return;
            }
        };

        bridge_subscription(
            subscription,
            events_tx,
            book_tx,
            notices_tx,
            caps_tx,
            commands_rx,
        )
        .await;
    });

    FeedHandle {
        events,
        book_events,
        notices,
        capabilities,
        latency: unsplit_latency(),
        commands,
        replay: None,
    }
}

/// Why a tab got no plugin, and until when a press starts none.
struct Refusal {
    reason: String,
    until: Instant,
}

impl Refusal {
    /// Say it, counting the wait down beside Reconnect.
    async fn tell(self, headline: String, notices_tx: &mpsc::Sender<FeedNotice>) {
        loop {
            let left = seconds_left(self.until);
            let step =
                left.map_or_else(|| self.reason.clone(), |left| held_step(&self.reason, left));
            let notice = FeedNotice::attention(headline.clone(), step);
            if notices_tx.send(notice).await.is_err() || left.is_none() {
                return;
            }
            tokio::time::sleep(Duration::from_secs(1)).await;
        }
    }
}

/// Subscribe to the plugin's hub, started by `start` when none runs.
///
/// A start may be a login a venue counts, so tabs that asked for the plugin
/// at `asked_at`, before a start failed, share that failure, and none starts
/// it again within `hold` of one that may have been refused.
async fn join(
    slot: &HubSlot,
    (asked_at, hold): (Instant, Duration),
    symbol: &str,
    backfill: usize,
    start: impl Future<Output = Result<PluginSessionHub, PluginError>>,
) -> Result<PluginSubscription, Refusal> {
    let mut slot = slot.lock().await;
    let running = slot.hub.as_ref().filter(|hub| !hub.is_closed());
    if let Some(sub) = running.and_then(|hub| hub.subscribe(symbol, Some(backfill)).ok()) {
        return Ok(sub);
    }
    if let Some((at, reason)) = &slot.failed {
        let until = *at + hold;
        if asked_at <= *at || seconds_left(until).is_some() {
            let reason = reason.clone();
            return Err(Refusal { reason, until });
        }
    }
    let held_until = slot.hub.as_ref().and_then(PluginSessionHub::held_until);
    if let Some(until) = held_until.filter(|until| seconds_left(*until).is_some()) {
        let reason = "It was started a moment ago and sent no market data since.".to_owned();
        return Err(Refusal { reason, until });
    }
    let started = match start.await {
        Ok(hub) => hub.subscribe(symbol, Some(backfill)).map(|sub| (hub, sub)),
        Err(error) => Err(error),
    };
    match started {
        Ok((hub, sub)) => {
            slot.hub = Some(hub);
            Ok(sub)
        }
        Err(error) => {
            let reason = error.to_string();
            let failed_at = Instant::now();
            slot.failed = Some((failed_at, reason.clone()));
            let until = failed_at + hold;
            Err(Refusal { reason, until })
        }
    }
}

/// Attach a [`FeedHandle`] directly to an already-running
/// [`PluginSessionHub`].
#[must_use]
pub fn spawn_with_hub(symbol: &str, hub: &PluginSessionHub) -> FeedHandle {
    let (events_tx, events) = mpsc::channel(2048);
    let (book_tx, book_events) = mpsc::channel(quantick_feed_plugin::BOOK_EVENT_CHANNEL_CAPACITY);
    let (notices_tx, notices) = mpsc::channel(32);
    let (caps_tx, capabilities) = watch::channel(ProviderKind::Plugin.capabilities());
    let (commands, commands_rx) = mpsc::channel(64);

    let hub = hub.clone();
    let symbol_owned = symbol.to_string();
    let backfill = initial_backfill_target();

    let spawn_bridge = async move {
        let subscription = match hub.subscribe(&symbol_owned, Some(backfill)) {
            Ok(sub) => sub,
            Err(err) => {
                let _ = notices_tx
                    .send(FeedNotice::attention(
                        format!("Plugin '{}' session closed", hub.plugin_id()),
                        err.to_string(),
                    ))
                    .await;
                return;
            }
        };
        bridge_subscription(
            subscription,
            events_tx,
            book_tx,
            notices_tx,
            caps_tx,
            commands_rx,
        )
        .await;
    };

    if let Ok(handle) = tokio::runtime::Handle::try_current() {
        handle.spawn(spawn_bridge);
    } else {
        plugin_runtime().spawn(spawn_bridge);
    }

    FeedHandle {
        events,
        book_events,
        notices,
        capabilities,
        latency: unsplit_latency(),
        commands,
        replay: None,
    }
}

/// Return an honest unconfigured [`FeedHandle`] carrying a
/// [`FeedNotice::Attention`] when no installed manifest is available for
/// `plugin_id`.
#[must_use]
pub fn spawn_unconfigured(plugin_id: &str, symbol: &str) -> FeedHandle {
    let (_events_tx, events) = mpsc::channel(1);
    let (_book_tx, book_events) = mpsc::channel(1);
    let (notices_tx, notices) = mpsc::channel(4);
    let (commands, _commands_rx) = mpsc::channel(1);

    let headline = format!("Provider plugin '{plugin_id}' for {symbol} is not installed");
    let next_step = format!(
        "Install and enable plugin '{plugin_id}' in the plugins directory, or select a built-in feed."
    );
    let _ = notices_tx.try_send(FeedNotice::attention(headline, next_step));

    FeedHandle {
        events,
        book_events,
        notices,
        capabilities: fixed_capabilities(ProviderKind::Plugin.capabilities()),
        latency: unsplit_latency(),
        commands,
        replay: None,
    }
}

async fn bridge_subscription(
    mut sub: PluginSubscription,
    events_tx: mpsc::Sender<FeedEvent>,
    book_tx: mpsc::Sender<quantick_orderbook::DepthEvent>,
    notices_tx: mpsc::Sender<FeedNotice>,
    caps_tx: watch::Sender<quantick_sources::config::FeedCapabilities>,
    mut commands_rx: mpsc::Receiver<FeedCommand>,
) {
    caps_tx.send_replace(*sub.capabilities.borrow());
    let mut earliest_trade_ms: Option<i64> = None;

    loop {
        tokio::select! {
            ev = sub.events.recv() => {
                let Some(ev) = ev else { break };
                track_earliest_trade(&ev, &mut earliest_trade_ms);
                if events_tx.send(ev).await.is_err() {
                    break;
                }
            }
            book = sub.book_events.recv() => {
                let Some(book) = book else { break };
                if book_tx.send(book).await.is_err() {
                    break;
                }
            }
            notice = sub.notices.recv() => {
                let Some(notice) = notice else { break };
                if notices_tx.send(map_notice(notice)).await.is_err() {
                    break;
                }
            }
            changed = sub.capabilities.changed() => {
                if changed.is_err() {
                    break;
                }
                caps_tx.send_replace(*sub.capabilities.borrow_and_update());
            }
            cmd = commands_rx.recv() => {
                let Some(cmd) = cmd else { break };
                if let Some(sub_cmd) = map_command(cmd, earliest_trade_ms)
                    && sub.commands.send(sub_cmd).await.is_err()
                {
                    break;
                }
            }
        }
    }
}

fn track_earliest_trade(event: &FeedEvent, earliest: &mut Option<i64>) {
    let min_in_batch =
        |trades: &[quantick_engine::Trade]| trades.iter().map(|t| t.timestamp_ms).min();
    let candidate = match event {
        FeedEvent::Live(trade) => Some(trade.timestamp_ms),
        FeedEvent::Backfilled(trades)
        | FeedEvent::HistoryPrepended(trades)
        | FeedEvent::LiveBatch(trades)
        | FeedEvent::Refilled(trades) => min_in_batch(trades),
        FeedEvent::OpeningPrepended { trades, .. } => min_in_batch(trades),
        _ => None,
    };
    if let Some(ts) = candidate {
        *earliest = Some(earliest.map_or(ts, |prev| prev.min(ts)));
    }
}

fn map_command(cmd: FeedCommand, earliest_trade_ms: Option<i64>) -> Option<SubscriberCommand> {
    match cmd {
        FeedCommand::SetBookCapture {
            enabled,
            initial_generation,
        } => Some(SubscriberCommand::SetBookCapture {
            enabled,
            initial_generation,
        }),
        FeedCommand::RestartBookCapture { initial_generation } => {
            Some(SubscriberCommand::RestartBookCapture { initial_generation })
        }
        FeedCommand::FetchOhlcv {
            interval_ms,
            span_ms,
            before_ms,
            slice_ms: _,
        } => Some(SubscriberCommand::FetchOhlcv {
            interval_ms,
            span_ms,
            before_ms,
        }),
        FeedCommand::LoadOlder { count } => Some(SubscriberCommand::LoadOlder {
            before_ms: earliest_trade_ms.unwrap_or(i64::MAX),
            count,
        }),
        FeedCommand::Pressed { at } => Some(SubscriberCommand::Restart { pressed_at: at }),
        // The hub keeps the seam itself.
        FeedCommand::ResumeAfter(_) | FeedCommand::Replay(_) => None,
    }
}

fn map_notice(notice: PluginNotice) -> FeedNotice {
    match notice {
        PluginNotice::Connected => FeedNotice::Connected,
        PluginNotice::Reconnecting { headline } => FeedNotice::Reconnecting { headline },
        PluginNotice::Clear => FeedNotice::Clear,
        PluginNotice::Working { headline } => FeedNotice::Working { headline },
        PluginNotice::Attention {
            headline,
            next_step,
            unlisted,
        } => FeedNotice::Attention {
            headline,
            next_step,
            unlisted,
        },
    }
}

#[cfg(test)]
#[path = "plugin_tests.rs"]
mod tests;
