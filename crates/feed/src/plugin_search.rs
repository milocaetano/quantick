//! The symbol search's asks: one question per plugin, never blocking a frame,
//! and the processes started for them stopped again.
//!
//! **Owner & contract:** [`poll`] takes the text typed and the plugins that are
//! on, and answers what each says now; [`close`] ends the search. A plugin that
//! is not running is started only when [`startable`], and stopped when the
//! search closes unless a tab took it over ([`adopt`]).

use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};
use std::time::{Duration, Instant};

use quantick_feed_plugin::{PluginManifest, PluginSessionHub};
use quantick_sources::plugin::{PluginCapabilityKind, PluginSymbolInfoWire, SettingKind};
use tokio::sync::oneshot;

use crate::plugin::{hub_slot_for, plugin_runtime};

/// The shortest text worth asking a venue about.
pub const MIN_QUERY_CHARS: usize = 2;
/// How long typing must pause before the plugins are asked.
const TYPING_PAUSE: Duration = Duration::from_millis(300);
/// After this a silent plugin is said to have given no answer. A later answer
/// still takes its place.
pub const ANSWER_WAIT: Duration = Duration::from_secs(10);
/// How long a search asked by a call, with no palette polling it, is kept.
const CALL_HOLD: Duration = Duration::from_secs(60);
/// The most markets remembered of one plugin, for when it is not running.
const REMEMBERED: usize = 500;

/// Where one plugin stands on the text asked.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AskState {
    Searching,
    NoAnswer,
    Answered,
    Failed(String),
    /// Switched off: not asked, never started, nothing to show.
    Off,
    /// Not running and not started for a search; its symbols are the matches
    /// of what it answered before.
    NotRunning,
}

/// One plugin's standing, and the markets to show for it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PluginReply {
    pub plugin_id: String,
    pub name: String,
    pub state: AskState,
    pub symbols: Vec<PluginSymbolInfoWire>,
}

/// A plugin to ask, as [`poll`] is told it.
pub type SearchPlugin = (PluginManifest, PathBuf);

/// Whether the user has the plugin of this id switched on now. Read off the
/// caller's thread: it may read the disk.
pub type IsOn = fn(&str) -> bool;

struct Ask {
    plugin_id: String,
    name: String,
    sent: Instant,
    answer: Option<oneshot::Receiver<(AskState, Vec<PluginSymbolInfoWire>)>>,
    reply: Option<(AskState, Vec<PluginSymbolInfoWire>)>,
}

#[derive(Default)]
struct Search {
    typed: String,
    typed_at: Option<Instant>,
    asked: String,
    asks: Vec<Ask>,
    closed: Arc<AtomicBool>,
    /// Polled since it last closed.
    live: bool,
    called_at: Option<Instant>,
}

fn search() -> MutexGuard<'static, Search> {
    static SEARCH: OnceLock<Mutex<Search>> = OnceLock::new();
    let search = SEARCH.get_or_init(Mutex::default);
    search
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// The plugins whose running process only a search started.
fn ours() -> MutexGuard<'static, BTreeSet<String>> {
    static OURS: OnceLock<Mutex<BTreeSet<String>>> = OnceLock::new();
    let ours = OURS.get_or_init(Mutex::default);
    ours.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

type Remembered = BTreeMap<String, BTreeMap<String, PluginSymbolInfoWire>>;

fn remembered() -> MutexGuard<'static, Remembered> {
    static LAST: OnceLock<Mutex<Remembered>> = OnceLock::new();
    let last = LAST.get_or_init(Mutex::default);
    last.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// Whether a search may start this plugin: market data alone, with no terminal
/// to wait on and nothing to log in with. A login is never spent on a search,
/// and a program that sends orders is never started by one.
#[must_use]
pub fn startable(manifest: &PluginManifest) -> bool {
    let data_only = !manifest.capabilities.is_empty()
        && (manifest.capabilities.iter()).all(|one| *one == PluginCapabilityKind::MarketData);
    let logs_in = (manifest.settings.iter())
        .any(|setting| setting.required || setting.kind == SettingKind::Secret);
    data_only && !manifest.bridged && !logs_in
}

/// What the plugins say of `query` now; never waits. Asks once typing pauses,
/// from [`MIN_QUERY_CHARS`] on; an answer to an older text is dropped.
pub fn poll(query: &str, plugins: &[SearchPlugin], is_on: IsOn) -> Vec<PluginReply> {
    let now = Instant::now();
    let mut search = search();
    search.typed(query, now);
    search.ask_when_paused(now, TYPING_PAUSE, plugins, is_on);
    search.replies(now)
}

/// As [`poll`] for a named call: asked at once, and kept a while with no
/// palette open.
pub fn call(query: &str, plugins: &[SearchPlugin], is_on: IsOn) -> Vec<PluginReply> {
    let now = Instant::now();
    let mut search = search();
    search.typed(query, now);
    search.called_at = Some(now);
    search.ask_when_paused(now, Duration::ZERO, plugins, is_on);
    search.replies(now)
}

/// The palette closed: forget the search and stop what only it started. A
/// search a call asked for lately is left to finish.
pub fn close() {
    let mut search = search();
    if !search.live || search.called_at.is_some_and(|at| at.elapsed() < CALL_HOLD) {
        return;
    }
    let ended = std::mem::take(&mut *search);
    drop(search);
    ended.closed.store(true, Ordering::SeqCst);
    let mut started: BTreeSet<String> = ours().clone();
    started.extend(ended.asks.into_iter().map(|ask| ask.plugin_id));
    for plugin_id in started {
        plugin_runtime().spawn(stop_if_ours(plugin_id));
    }
}

/// A tab or a candle request took the plugin over: its process now ends as any
/// feed's does.
pub(crate) fn adopt(plugin_id: &str) {
    ours().remove(plugin_id);
}

/// Stop the process a search started, once any start under way is over, unless
/// a newer search or a tab wants it.
async fn stop_if_ours(plugin_id: String) {
    let slot = hub_slot_for(&plugin_id);
    let mut guard = slot.lock().await;
    let wanted = search().asks.iter().any(|ask| ask.plugin_id == plugin_id);
    if wanted || !ours().remove(&plugin_id) {
        return;
    }
    if let Some(hub) = guard.take() {
        hub.stop().await;
    }
}

impl Search {
    fn typed(&mut self, query: &str, now: Instant) {
        self.live = true;
        let query = query.trim();
        if self.typed != query {
            query.clone_into(&mut self.typed);
            self.typed_at = Some(now);
            if self.typed != self.asked {
                self.asked.clear();
                self.asks.clear();
            }
        }
    }

    fn ask_when_paused(
        &mut self,
        now: Instant,
        pause: Duration,
        plugins: &[SearchPlugin],
        is_on: IsOn,
    ) {
        let paused = (self.typed_at).is_some_and(|at| now.duration_since(at) >= pause);
        let long_enough = self.typed.chars().count() >= MIN_QUERY_CHARS;
        if !paused || !long_enough || self.asked == self.typed {
            return;
        }
        self.asked.clone_from(&self.typed);
        self.asks = plugins
            .iter()
            .map(|plugin| {
                let (reply, answer) = oneshot::channel();
                let closed = Arc::clone(&self.closed);
                let asking = ask(plugin.clone(), self.asked.clone(), closed, is_on);
                plugin_runtime().spawn(async move {
                    let _ = reply.send(asking.await);
                });
                Ask {
                    plugin_id: plugin.0.id.clone(),
                    name: plugin.0.name.clone(),
                    sent: now,
                    answer: Some(answer),
                    reply: None,
                }
            })
            .collect();
    }

    fn replies(&mut self, now: Instant) -> Vec<PluginReply> {
        let asked = &self.asked;
        (self.asks.iter_mut())
            .map(|ask| ask.standing(now, asked))
            .collect()
    }
}

impl Ask {
    fn standing(&mut self, now: Instant, asked: &str) -> PluginReply {
        if let Some(answer) = self.answer.as_mut() {
            match answer.try_recv() {
                Ok(reply) => (self.reply, self.answer) = (Some(reply), None),
                Err(oneshot::error::TryRecvError::Empty) => {}
                Err(oneshot::error::TryRecvError::Closed) => {
                    let ended = AskState::Failed("the search stopped".to_owned());
                    (self.reply, self.answer) = (Some((ended, Vec::new())), None);
                }
            }
        }
        let (state, mut symbols) = self.reply.clone().unwrap_or_else(|| {
            let waited = now.duration_since(self.sent) >= ANSWER_WAIT;
            let state = if waited {
                AskState::NoAnswer
            } else {
                AskState::Searching
            };
            (state, Vec::new())
        });
        if state != AskState::Answered {
            symbols = matching(&self.plugin_id, asked);
        }
        PluginReply {
            plugin_id: self.plugin_id.clone(),
            name: self.name.clone(),
            state,
            symbols,
        }
    }
}

/// What the plugin answered before that matches `query`.
fn matching(plugin_id: &str, query: &str) -> Vec<PluginSymbolInfoWire> {
    let needle = query.to_lowercase();
    let last = remembered();
    let known = last.get(plugin_id).into_iter().flat_map(BTreeMap::values);
    known
        .filter(|one| {
            let described = one.description.as_deref().unwrap_or_default();
            one.symbol.to_lowercase().contains(&needle)
                || described.to_lowercase().contains(&needle)
        })
        .cloned()
        .collect()
}

fn remember(plugin_id: &str, symbols: &[PluginSymbolInfoWire]) {
    let mut last = remembered();
    let known = last.entry(plugin_id.to_owned()).or_default();
    if known.len() + symbols.len() > REMEMBERED {
        known.clear();
    }
    let kept = symbols.iter().take(REMEMBERED);
    known.extend(kept.map(|one| (one.symbol.clone(), one.clone())));
}

/// Ask one plugin, starting it first when a search may.
async fn ask(
    (manifest, install_dir): SearchPlugin,
    query: String,
    closed: Arc<AtomicBool>,
    is_on: IsOn,
) -> (AskState, Vec<PluginSymbolInfoWire>) {
    if !is_on(&manifest.id) {
        return (AskState::Off, Vec::new());
    }
    let failed = |why: String| (AskState::Failed(why), Vec::new());
    let hub = {
        let slot = hub_slot_for(&manifest.id);
        let mut guard = slot.lock().await;
        match guard.as_ref().filter(|hub| !hub.is_closed()) {
            Some(running) => running.clone(),
            None if closed.load(Ordering::SeqCst) || !startable(&manifest) => {
                return (AskState::NotRunning, Vec::new());
            }
            None => match PluginSessionHub::spawn_process(&manifest, &install_dir).await {
                Ok(fresh) => {
                    ours().insert(manifest.id.clone());
                    *guard = Some(fresh.clone());
                    fresh
                }
                Err(error) => return failed(format!("failed to start: {error}")),
            },
        }
    };
    let answer = match hub.list_symbols(&query) {
        Ok(answer) => answer.await,
        Err(error) => return failed(error.to_string()),
    };
    match answer {
        Ok(Ok(symbols)) => {
            remember(&manifest.id, &symbols);
            (AskState::Answered, symbols)
        }
        Ok(Err(why)) => failed(why.to_string()),
        Err(_) => failed("the plugin's session ended".to_owned()),
    }
}

#[cfg(test)]
#[path = "plugin_search_tests.rs"]
mod plugin_search_tests;
