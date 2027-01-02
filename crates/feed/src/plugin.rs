//! Feed-host adapter for out-of-process provider plugins.
//!
//! **Owner & contract:** Bridges [`quantick_plugin_host::PluginSessionHub`] to
//! the provider-agnostic [`FeedHandle`] port. Maintains a process-wide
//! registry of active hubs keyed by `plugin_id` so multiple chart tabs for the
//! same plugin multiplex onto **one** supervised
//! plugin process, and automatically shuts it down when the last tab closes.

use quantick_engine::invariant::Invariant;
use quantick_workspace::market_list::{MissingPlugin, PluginMissing};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use quantick_engine::Bar;
use quantick_plugin_host::{
    PluginError, PluginManifest, PluginNotice, PluginSessionHub, PluginSubscription,
    SubscriberCommand,
};
use quantick_sources::feed_event::FeedEvent;
use quantick_sources::ohlcv::OhlcvSlice;
use tokio::runtime::{Builder, Runtime};
use tokio::sync::{Mutex as AsyncMutex, mpsc, watch};

use crate::{
    DEFAULT_BACKFILL_TARGET, FeedCommand, FeedHandle, fixed_capabilities, initial_backfill_target,
    unsplit_latency,
};
use quantick_sources::config::{
    FeedCapabilities, PLUGIN_PROVIDER, provider_manifest, starting_capabilities,
};
use quantick_sources::feed_event::FeedNotice;
use quantick_sources::feed_event::{FeedContinuity, FeedGap, MIN_MARKED_GAP_MS};
use quantick_sources::seams::ResumeSeam;

type HubSlot = Arc<AsyncMutex<Option<PluginSessionHub>>>;

/// Shared tokio runtime hosting supervised provider plugin hubs and their
/// `FeedHandle` bridge tasks.
pub(crate) fn plugin_runtime() -> &'static Runtime {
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
fn hub_slots() -> std::sync::MutexGuard<'static, BTreeMap<String, HubSlot>> {
    static REGISTRY: OnceLock<Mutex<BTreeMap<String, HubSlot>>> = OnceLock::new();
    let map = REGISTRY.get_or_init(|| Mutex::new(BTreeMap::new()));
    map.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

pub(crate) fn hub_slot_for(plugin_id: &str) -> HubSlot {
    hub_slots()
        .entry(plugin_id.to_string())
        .or_insert_with(|| Arc::new(AsyncMutex::new(None)))
        .clone()
}

/// End every plugin process nothing ever subscribed to, which only a symbol
/// search leaves, unless `wanted` says a search is under way. A start under
/// way is waited for, and a subscription that waits on the slot meanwhile
/// finds it empty and starts the process again.
pub(crate) fn end_unused(wanted: fn() -> bool) {
    let slots: Vec<HubSlot> = hub_slots().values().cloned().collect();
    for slot in slots {
        plugin_runtime().spawn(async move {
            let mut guard = slot.lock().await;
            if let Some(hub) = guard.as_ref().filter(|_| !wanted())
                && hub.end_unless_subscribed().await
            {
                *guard = None;
            }
        });
    }
}

/// Stop the plugin's process, so that its next start reads what is saved now.
/// Returns at once: every [`spawn`] and candle request after this waits until
/// the old process's stop is over, as some brokers allow one login. That is its
/// exit, asked or killed; one that survives being killed is given up on after a
/// limit, said in the log, and may still run. A feed already open ends, and its
/// tab is to be reconnected; a candle request under way ends unanswered.
pub fn restart(plugin_id: &str) {
    let fresh = HubSlot::default();
    let closed = Arc::clone(&fresh).try_lock_owned();
    let Some(old) = hub_slots().insert(plugin_id.to_string(), fresh) else {
        return;
    };
    plugin_runtime().spawn(async move {
        // A start under way holds the old slot until it has its hub.
        let hub = old.lock().await.take();
        if let Some(hub) = hub {
            hub.stop().await;
        }
        drop(closed);
    });
}

/// Process-wide table of installed & enabled plugin manifests keyed by
/// `plugin_id`.
fn installed_plugins() -> &'static Mutex<BTreeMap<String, (PluginManifest, PathBuf)>> {
    static INSTALLED: OnceLock<Mutex<BTreeMap<String, (PluginManifest, PathBuf)>>> =
        OnceLock::new();
    INSTALLED.get_or_init(|| Mutex::new(BTreeMap::new()))
}

/// Register the process's installed & enabled provider plugins so
/// [`crate::spawn`] can resolve a `plugin_id` to its manifest and install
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

/// The manifest and folder of the installed, enabled plugin that answers for
/// provider `id`: the plugin of that id, else the first listing such a feed.
pub fn installed(id: &str) -> Option<(PluginManifest, PathBuf)> {
    let guard = installed_plugins()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let listed = || guard.values().find(|(manifest, _)| manifest.answers(id));
    guard.get(id).or_else(listed).cloned()
}

/// Whether `provider`, installed or built in, declares `[replay]`, and the
/// name the user knows it by. Asked while painting: nothing is read or copied
/// beyond the name.
pub fn replay_provider(provider: &str) -> (bool, String) {
    with_manifest(provider, |manifest, found| {
        // One nothing is known of goes by its own id, not the stand-in's name.
        let known = found || manifest.id == provider;
        let name = known.then_some(&manifest.name);
        let name = name.map_or_else(|| provider.to_owned(), Clone::clone);
        (manifest.replay.is_some(), name)
    })
}

/// Read `provider`'s manifest, installed or built in: whether it was found, or
/// is the stand-in.
fn with_manifest<T>(provider: &str, read: impl FnOnce(&PluginManifest, bool) -> T) -> T {
    let guard = installed_plugins()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let listed = || guard.values().find(|(one, _)| one.answers(provider));
    let found = guard.get(provider).or_else(listed).map(|(one, _)| one);
    let manifest = found.unwrap_or_else(|| provider_manifest(provider));
    read(manifest, found.is_some())
}

/// What `provider`'s feed takes, when it would not take `symbol`.
#[must_use]
pub fn refused_symbol(provider: &str, symbol: &str) -> Option<String> {
    with_manifest(provider, |manifest, _| {
        manifest.refused_symbol(provider, symbol)
    })
}

/// `symbol` as `provider`'s feed reads it, `None` when it would not take it.
/// A feed's own suffix is read in whatever case it was typed.
#[must_use]
pub fn taken_symbol(provider: &str, symbol: &str) -> Option<String> {
    let cased = with_manifest(provider, |manifest, _| {
        let own = manifest.feeds.iter().find(|feed| feed.id == provider);
        let suffix = own.and_then(|feed| feed.symbol_suffix.as_deref())?;
        let at = symbol.len().checked_sub(suffix.len())?;
        let (stem, end) = (symbol.get(..at)?, symbol.get(at..)?);
        let typed = end.eq_ignore_ascii_case(suffix);
        typed.then(|| format!("{}{suffix}", stem.to_ascii_uppercase()))
    });
    let symbol = cased.unwrap_or_else(|| symbol.to_owned());
    refused_symbol(provider, &symbol)
        .is_none()
        .then_some(symbol)
}

/// Spawn a live [`FeedHandle`] for `symbol` backed by the installed plugin
/// `manifest` in `install_dir`.
///
/// The provider asked for may be one of its feeds, so the hub is keyed by
/// `manifest.id`. Multiple calls for one plugin reuse a single running
/// [`PluginSessionHub`] (and single child process) until the last tab closes.
#[must_use]
pub fn spawn(symbol: &str, manifest: &PluginManifest, install_dir: &Path) -> FeedHandle {
    let (events_tx, events) = mpsc::channel(2048);
    let (book_tx, book_events) = mpsc::channel(quantick_plugin_host::BOOK_EVENT_CHANNEL_CAPACITY);
    let (notices_tx, notices) = mpsc::channel(32);
    let (caps_tx, capabilities) =
        watch::channel(FeedCapabilities::from(manifest.starting_capabilities));
    let (commands, commands_rx) = mpsc::channel(64);

    let _ = notices_tx.try_send(FeedNotice::working(format!(
        "starting plugin {}",
        manifest.name
    )));

    let slot = hub_slot_for(&manifest.id);
    let manifest_owned = manifest.clone();
    let install_dir_owned = install_dir.to_path_buf();
    let symbol_owned = symbol.to_string();
    let backfill = initial_backfill_target(DEFAULT_BACKFILL_TARGET);

    plugin_runtime().spawn(async move {
        let subscribe = |hub: &PluginSessionHub| hub.subscribe(&symbol_owned, Some(backfill));
        let subscription = match attach(&slot, &manifest_owned, &install_dir_owned, subscribe).await
        {
            Ok(subscription) => subscription,
            Err((failed, err)) => {
                let _ = notices_tx
                    .send(FeedNotice::attention(
                        format!("Plugin '{}' {failed}", manifest_owned.name),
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

/// Subscribe on the plugin's running session, starting one when there is
/// none. The error says which of the two failed.
async fn attach(
    slot: &HubSlot,
    manifest: &PluginManifest,
    install_dir: &Path,
    subscribe: impl Fn(&PluginSessionHub) -> Result<PluginSubscription, PluginError>,
) -> Result<PluginSubscription, (&'static str, PluginError)> {
    let mut guard = slot.lock().await;
    let running = guard.as_ref().filter(|hub| !hub.is_closed());
    if let Some(subscription) = running.and_then(|hub| subscribe(hub).ok()) {
        return Ok(subscription);
    }
    let fresh = PluginSessionHub::spawn_process(manifest, install_dir)
        .await
        .map_err(|error| ("failed to start", error))?;
    let subscription = subscribe(&fresh).map_err(|error| ("session closed", error))?;
    *guard = Some(fresh);
    Ok(subscription)
}

/// Why no candles came from a plugin.
#[derive(Debug, thiserror::Error)]
pub(crate) enum CandlesError {
    #[error("no plugin that is on serves '{0}'")]
    NoPlugin(String),
    #[error("plugin '{plugin}' {failed}: {source}")]
    Session {
        plugin: String,
        failed: &'static str,
        source: PluginError,
    },
    #[error("the plugin's session ended")]
    Ended,
    #[error("the plugin did not answer in time")]
    Silent,
}

/// The longest one candle request is waited for.
const CANDLES_WAIT: Duration = Duration::from_secs(60);

/// One run of venue candles for `symbol`, asked over the plugin's session with
/// no tape, oldest first, and whether they cover the whole span.
pub(crate) async fn candles(
    manifest: &PluginManifest,
    install_dir: &Path,
    symbol: &str,
    (interval_ms, span_ms): (i64, i64),
) -> Result<(Vec<Bar>, bool), CandlesError> {
    let subscribe = |hub: &PluginSessionHub| hub.subscribe_candles(symbol);
    let slot = hub_slot_for(&manifest.id);
    let subscription = attach(&slot, manifest, install_dir, subscribe)
        .await
        .map_err(|(failed, source)| CandlesError::Session {
            plugin: manifest.id.clone(),
            failed,
            source,
        })?;
    ask_candles(subscription, interval_ms, span_ms).await
}

async fn ask_candles(
    mut subscription: PluginSubscription,
    interval_ms: i64,
    span_ms: i64,
) -> Result<(Vec<Bar>, bool), CandlesError> {
    let request = SubscriberCommand::FetchOhlcv {
        interval_ms,
        span_ms,
        before_ms: None,
    };
    let sent = subscription.commands.send(request).await;
    sent.map_err(|_| CandlesError::Ended)?;
    let answer = async {
        // Slices go newest first.
        let mut slices = Vec::new();
        loop {
            let event = subscription.events.recv().await;
            let event = event.ok_or(CandlesError::Ended)?;
            if let FeedEvent::OhlcvHistory { bars, slice, .. } = event {
                slices.push(bars);
                if let OhlcvSlice::Last { complete } = slice {
                    let bars = slices.into_iter().rev().flatten().collect();
                    return Ok((bars, complete));
                }
            }
        }
    };
    tokio::time::timeout(CANDLES_WAIT, answer)
        .await
        .map_err(|_| CandlesError::Silent)?
}

/// Attach a [`FeedHandle`] directly to an already-running
/// [`PluginSessionHub`].
#[must_use]
pub fn spawn_with_hub(symbol: &str, hub: &PluginSessionHub) -> FeedHandle {
    let (events_tx, events) = mpsc::channel(2048);
    let (book_tx, book_events) = mpsc::channel(quantick_plugin_host::BOOK_EVENT_CHANNEL_CAPACITY);
    let (notices_tx, notices) = mpsc::channel(32);
    let (caps_tx, capabilities) = watch::channel(starting_capabilities(PLUGIN_PROVIDER));
    let (commands, commands_rx) = mpsc::channel(64);

    let hub = hub.clone();
    let symbol_owned = symbol.to_string();
    let backfill = initial_backfill_target(DEFAULT_BACKFILL_TARGET);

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

/// The providers with no running plugin, as the launch read them.
static MISSING: OnceLock<BTreeMap<String, MissingPlugin>> = OnceLock::new();

/// Say why each provider has no running plugin, for the notice of
/// [`spawn_unconfigured`]; any other is said not to be installed.
pub fn configure_missing_plugins(missing: impl IntoIterator<Item = (String, MissingPlugin)>) {
    let _ = MISSING.set(missing.into_iter().collect());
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

    let told = MISSING.get().and_then(|missing| missing.get(plugin_id));
    let advice = told.map_or_else(
        || {
            let plugin = plugin_id.to_owned();
            let why = PluginMissing::NotInstalled;
            MissingPlugin { plugin, why }.advice()
        },
        MissingPlugin::advice,
    );
    // The chart shows only the headline, so it says what to do.
    let headline = format!("{symbol}: {advice}");
    let next_step = format!("{advice}; or pick another feed.");
    let _ = notices_tx.try_send(FeedNotice::attention(headline, next_step));

    FeedHandle {
        events,
        book_events,
        notices,
        capabilities: fixed_capabilities(starting_capabilities(PLUGIN_PROVIDER)),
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
    caps_tx: watch::Sender<FeedCapabilities>,
    mut commands_rx: mpsc::Receiver<FeedCommand>,
) {
    caps_tx.send_replace(*sub.capabilities.borrow());
    let mut chart_start = ChartStart::default();

    loop {
        tokio::select! {
            // The seam of a kept chart is known before its opening is judged.
            biased;
            cmd = commands_rx.recv() => {
                let Some(cmd) = cmd else { break };
                if let FeedCommand::ResumeAfter(seam) = &cmd {
                    chart_start.resume(seam);
                }
                if let Some(sub_cmd) = map_command(cmd, chart_start.ms)
                    && sub.commands.send(sub_cmd).await.is_err()
                {
                    break;
                }
            }
            ev = sub.events.recv() => {
                let Some(ev) = ev else { break };
                // What the hub said before a page reaches the chart before it:
                // a history run judges the page by these.
                if sub.capabilities.has_changed().unwrap_or(false) {
                    caps_tx.send_replace(*sub.capabilities.borrow_and_update());
                }
                chart_start.hear(&ev);
                if let Some(hole) = chart_start.unverified(&ev)
                    && events_tx.send(hole).await.is_err()
                {
                    break;
                }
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
        }
    }
    // A dying plugin's last words, `attention` above all, decide whether it is
    // tried again.
    while let Ok(notice) = sub.notices.try_recv() {
        let _ = notices_tx.try_send(map_notice(notice));
    }
}

/// Where the chart's prints start, which *load older* pages back from.
#[derive(Default)]
struct ChartStart {
    ms: Option<i64>,
    /// The chart kept its prints across a reconnect.
    resumed: bool,
    /// The newest print a kept chart held, until the new session's first ones.
    held_ms: Option<i64>,
}

impl ChartStart {
    /// A kept chart starts where it did, whatever this session's opening holds.
    fn resume(&mut self, seam: &ResumeSeam) {
        (self.ms, self.resumed) = (Some(seam.oldest_ms), true);
        self.held_ms = Some(seam.last_ms);
    }

    /// A new session that does not reach back to the held print lost what
    /// traded between, however short. The chart marks a long silence itself.
    fn unverified(&mut self, event: &FeedEvent) -> Option<FeedEvent> {
        let trades = match event {
            FeedEvent::Backfilled(trades) | FeedEvent::LiveBatch(trades) => trades.as_slice(),
            FeedEvent::Live(trade) => std::slice::from_ref(trade),
            _ => return None,
        };
        let from_ms = self.held_ms?;
        let to_ms = trades.iter().map(|trade| trade.timestamp_ms).min()?;
        self.held_ms = None;
        let gap = FeedGap { from_ms, to_ms };
        (to_ms > from_ms && gap.duration_ms() < MIN_MARKED_GAP_MS).then_some(FeedEvent::Continuity(
            FeedContinuity {
                gap: Some(gap),
                missing_messages: None,
                non_monotonic: false,
            },
        ))
    }

    /// Follow what the chart is handed. A kept chart drops the part of an
    /// opening older than its own prints: only a page takes it further back.
    fn hear(&mut self, event: &FeedEvent) {
        let trades = match event {
            FeedEvent::HistoryPrepended(trades) => trades.as_slice(),
            _ if self.resumed => return,
            FeedEvent::Live(trade) => std::slice::from_ref(trade),
            FeedEvent::Backfilled(trades)
            | FeedEvent::LiveBatch(trades)
            | FeedEvent::Refilled(trades)
            | FeedEvent::OpeningPrepended { trades, .. } => trades,
            _ => return,
        };
        let oldest = trades.iter().map(|trade| trade.timestamp_ms).min();
        self.ms = self.ms.into_iter().chain(oldest).min();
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
