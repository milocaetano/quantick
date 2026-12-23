//! The hub's half of a restart ([`crate::restart`]).
//!
//! Contract: the session that ended is gone, process and all, before the next
//! starts; its tabs keep what they hold, hear no print twice, and see the
//! stretch no session covered as a gap.

use std::time::{Duration, Instant};

use quantick_orderbook::{DepthEvent, DepthStatus};
use quantick_sources::feed_event::{FeedContinuity, FeedEvent, FeedGap};
use quantick_sources::ohlcv::OhlcvSlice;
use quantick_sources::plugin::{HostToPluginMsg, PluginTradeWire};
use tracing::{debug, warn};

use super::{HubActor, Link, PluginNotice};
use crate::restart::{IN_FLIGHT, held_step, may_pass, seconds_left};

/// What the plugin asked of the trader.
pub(super) struct Asked {
    /// The symbol it is about; `None` for the whole session.
    symbol: Option<String>,
    headline: String,
    next_step: String,
    at: Instant,
}

impl Asked {
    fn is_for(&self, symbol: &str) -> bool {
        self.symbol.as_deref().is_none_or(|own| own == symbol)
    }

    fn notice(&self) -> PluginNotice {
        PluginNotice::Attention {
            headline: self.headline.clone(),
            next_step: self.next_step.clone(),
            unlisted: None,
        }
    }
}

/// A symbol's seam across a restart: prints at or before `floor_ms` were
/// delivered by the session that ended.
pub(super) struct Outage {
    pub(super) floor_ms: i64,
    /// The newest print a backfill has refilled since.
    refilled_ms: i64,
    /// The new prints reach back to the floor, or the gap was told.
    closed: bool,
}

impl HubActor {
    /// The trader pressed for the plugin: at once when none runs, and in
    /// place of one that is quiet or asked for the trader. One that delivers
    /// is left alone, and so is a press older than the last start, which
    /// answered it: each start may be a login a venue counts. During the hold
    /// after one, a press starts nothing.
    pub(super) async fn restart_asked(&mut self, sub_id: u64, pressed_at: Instant) {
        let answered = self.tried_at.is_some_and(|tried_at| pressed_at <= tried_at);
        if self.launch.is_none() || answered {
            return;
        }
        let held = self.hold_left().is_some();
        if let Some(link) = &self.link {
            let quiet = link.heard.elapsed() >= self.restarts.policy.quiet;
            if held || !(quiet || self.asked.is_some()) {
                self.say_waiting(sub_id);
                return;
            }
            self.lose_session("starting it again was asked").await;
        } else if held {
            return;
        }
        self.start_as_asked();
        self.say_down(PluginNotice::Working {
            headline: format!("starting plugin '{}' again", self.plugin_id),
        });
    }

    /// Answer a press on a plugin that runs and has yet to deliver, unless
    /// the tab reads what the plugin asked for.
    fn say_waiting(&mut self, sub_id: u64) {
        let (Some(link), Some(sub)) = (&mut self.link, self.subscribers.get(&sub_id)) else {
            return;
        };
        let asked = self.asked.as_ref();
        if link.delivered || asked.is_some_and(|asked| asked.is_for(&sub.symbol)) {
            return;
        }
        let _ = sub.notices_tx.try_send(PluginNotice::Working {
            headline: format!(
                "plugin '{}' is running; waiting for its first market data",
                self.plugin_id
            ),
        });
        link.waiting.insert(sub_id);
    }

    /// Start the plugin at once, as the trader's own start.
    fn start_as_asked(&mut self) {
        self.restarts.asked();
        self.asked = None;
        self.told_left = None;
        self.retry_at = Some(Instant::now());
    }

    /// Let no press start the plugin for a while.
    pub(super) fn hold(&mut self) {
        let hold = self.restarts.policy.hold;
        if self.launch.is_some() && !hold.is_zero() {
            self.held_until.send_replace(Some(Instant::now() + hold));
            self.told_left = Some(0);
        }
    }

    fn hold_left(&self) -> Option<u64> {
        let until = *self.held_until.borrow();
        until.and_then(seconds_left)
    }

    /// Count a hold down in the words beside Reconnect, each second once.
    pub(super) fn tell_hold(&mut self) {
        let left = self.hold_left();
        let fresh = |asked: &Asked| asked.at.elapsed() < IN_FLIGHT;
        if self.told_left.is_none()
            || self.told_left == left
            || self.asked.as_ref().is_some_and(fresh)
        {
            return;
        }
        self.told_left = left;
        let words = (self.down.clone()).or_else(|| self.asked.as_ref().map(Asked::notice));
        let Some(PluginNotice::Attention {
            headline,
            next_step,
            unlisted,
        }) = words
        else {
            return;
        };
        let notice = PluginNotice::Attention {
            headline,
            next_step: match left {
                Some(left) => held_step(&next_step, left),
                None => next_step,
            },
            unlisted,
        };
        let asked = self.asked.as_ref();
        for sub in self.subscribers.values() {
            if asked.is_none_or(|asked| asked.is_for(&sub.symbol)) {
                let _ = sub.notices_tx.try_send(notice.clone());
            }
        }
    }

    /// Live market data proves the login, unless it was on its way when the
    /// plugin asked for the trader: the hold ends, and the words that told
    /// tabs to wait go.
    pub(super) fn data_came(&mut self) {
        let in_flight = |asked: &Asked| asked.at.elapsed() < IN_FLIGHT;
        if self.asked.as_ref().is_some_and(in_flight) {
            return;
        }
        let Some(link) = &mut self.link else {
            return;
        };
        link.heard = Instant::now();
        link.delivered = true;
        let waiting = std::mem::take(&mut link.waiting);
        if self.told_left.is_some() {
            self.held_until.send_replace(None);
            // A warning may come amid live data: its own words stay.
            if self.told_left == Some(0) {
                self.told_left = None;
            }
            self.tell_hold();
        }
        self.asked = None;
        for sub in waiting.iter().filter_map(|id| self.subscribers.get(id)) {
            let _ = sub.notices_tx.try_send(PluginNotice::Clear);
        }
    }

    /// Keep what the plugin asks of the trader. New words for the whole
    /// session may be a refused login, which holds the next one back.
    pub(super) fn heard_notice(&mut self, symbol: Option<&str>, notice: &PluginNotice) {
        let PluginNotice::Attention {
            headline,
            next_step,
            unlisted,
        } = notice
        else {
            self.asked = None;
            return;
        };
        if let Some(link) = &mut self.link {
            let told = |id: &u64| {
                let sub = self.subscribers.get(id);
                sub.is_some_and(|sub| symbol.is_none_or(|symbol| symbol == sub.symbol))
            };
            link.waiting.retain(|id| !told(id));
        }
        let known = (self.asked.as_ref())
            .is_some_and(|asked| asked.headline == *headline && asked.next_step == *next_step);
        if unlisted.is_some() || known {
            return;
        }
        self.asked = Some(Asked {
            symbol: symbol.map(str::to_owned),
            headline: headline.clone(),
            next_step: next_step.clone(),
            at: Instant::now(),
        });
        if symbol.is_none() {
            self.hold();
        }
    }

    /// Tell a tab that joined what the others heard of the plugin's state.
    pub(super) fn tell_joined(&mut self, sub_id: u64) {
        let Some(sub) = self.subscribers.get(&sub_id) else {
            return;
        };
        let say = |notice| {
            let _ = sub.notices_tx.try_send(notice);
        };
        if let Some(down) = &self.down {
            say(self.dropped("no session is running"));
            say(down.clone());
        } else if self.link.is_some() {
            let asked = self.asked.as_ref();
            if let Some(asked) = asked.filter(|asked| asked.is_for(&sub.symbol)) {
                say(asked.notice());
            }
        } else if self.retry_at.is_none() {
            // The last tab left, which ended the plugin, and this one came.
            if self.hold_left().is_some() {
                let reason = "its last chart was closed";
                self.say_down(self.dropped(reason));
                self.plan_restart(reason, false);
            } else {
                self.start_as_asked();
            }
        }
    }

    /// The word that takes a tab's link off "connected".
    fn dropped(&self, reason: &str) -> PluginNotice {
        PluginNotice::Reconnecting {
            headline: format!("Plugin '{}' disconnected: {reason}", self.plugin_id),
        }
    }

    /// The session ended by itself: plan its restart. `false` ends the hub.
    pub(super) async fn session_ended(&mut self, reason: &str) -> bool {
        self.lose_session(reason).await;
        if self.launch.is_some() {
            self.plan_restart(reason, true);
        }
        self.launch.is_some()
    }

    /// Wait for the next try, or say that there is none and why.
    fn plan_restart(&mut self, reason: &str, may_pass: bool) {
        let id = &self.plugin_id;
        let asked = self.asked.take();
        let wait = if asked.is_none() && may_pass {
            self.restarts.next_wait()
        } else {
            None
        };
        self.retry_at = wait.map(|wait| Instant::now() + wait);
        let notice = match (wait, asked) {
            (Some(wait), _) => PluginNotice::Reconnecting {
                headline: format!(
                    "Plugin '{id}' stopped: {reason}. Starting it again in {} s",
                    wait.as_secs()
                ),
            },
            (
                None,
                Some(Asked {
                    headline,
                    next_step,
                    ..
                }),
            ) => PluginNotice::Attention {
                headline: format!("Plugin '{id}' stopped: {headline}"),
                next_step: format!("{next_step} Then press Reconnect to start it again.")
                    .trim_start()
                    .to_owned(),
                unlisted: None,
            },
            (None, None) if self.restarts.is_barren() => PluginNotice::Attention {
                headline: format!("Plugin '{id}' stopped before it sent any market data"),
                next_step: format!(
                    "The login or the service may be refusing it ({reason}). \
                     Press Reconnect to try again."
                ),
                unlisted: None,
            },
            (None, None) => PluginNotice::Attention {
                headline: format!("Plugin '{id}' stopped and is not being started again"),
                next_step: format!("{reason}. Press Reconnect to start it again."),
                unlisted: None,
            },
        };
        warn!(plugin_id = %id, reason, wait = ?wait, "plugin session ended");
        self.say_down(notice);
        if self.restarts.is_barren() {
            self.hold();
        }
    }

    /// Start the plugin and ask it for all the tabs still want.
    pub(super) async fn start_again(&mut self) {
        self.retry_at = None;
        let Some(launch) = &self.launch else {
            return;
        };
        let starting = launch();
        let started = starting.await;
        self.tried_at = Some(Instant::now());
        self.hold();
        let (hello, transport, process) = match started {
            Ok(launched) => launched,
            Err(error) => {
                self.restarts.ended(Duration::ZERO, false);
                self.plan_restart(&error.to_string(), may_pass(&error));
                return;
            }
        };
        self.link = Some(Link::new(transport, process));
        self.down = None;
        self.session_caps = hello.capabilities.to_feed_capabilities();
        for sub in self.subscribers.values() {
            if !self.symbol_caps.contains_key(&sub.symbol) {
                sub.caps_tx.send_replace(self.session_caps);
            }
        }
        for symbol in self.tape_refcounts.keys().cloned().collect::<Vec<_>>() {
            let tabs = self.subscribers.values().filter(|sub| sub.symbol == symbol);
            let backfill_count = tabs.filter_map(|sub| sub.backfill_count).max();
            self.tell(&HostToPluginMsg::SubscribeTape {
                symbol,
                backfill_count,
            })
            .await;
        }
        for symbol in self.book_refcounts.keys().cloned().collect::<Vec<_>>() {
            self.tell(&HostToPluginMsg::SubscribeBook {
                symbol,
                depth: None,
            })
            .await;
        }
    }

    /// Tell every tab, and the next to join, why no session runs.
    fn say_down(&mut self, notice: PluginNotice) {
        for sub in self.subscribers.values() {
            let _ = sub.notices_tx.try_send(notice.clone());
        }
        self.down = Some(notice);
    }

    /// The prints of a backfill the tabs do not hold, its gap marked.
    pub(super) fn refilled_prints(
        &mut self,
        symbol: &str,
        wires: Vec<PluginTradeWire>,
    ) -> Vec<PluginTradeWire> {
        let (gap, mut wires) = self.past_outage(symbol, wires);
        if let Some(gap) = gap {
            self.mark_gap(symbol, gap);
        }
        if let Some(outage) = self.outages.get_mut(symbol) {
            // The plugin may send its whole window twice before a live print.
            let known = wires.partition_point(|wire| wire.timestamp_ms <= outage.refilled_ms);
            wires.drain(..known);
            if let Some(last) = wires.last() {
                outage.refilled_ms = last.timestamp_ms;
            }
        }
        wires
    }

    /// The prints of `wires` that no earlier session delivered, and the gap
    /// before them when they do not reach back to it.
    pub(super) fn past_outage(
        &mut self,
        symbol: &str,
        mut wires: Vec<PluginTradeWire>,
    ) -> (Option<FeedGap>, Vec<PluginTradeWire>) {
        let Some(outage) = self.outages.get_mut(symbol) else {
            return (None, wires);
        };
        let known = wires.partition_point(|wire| wire.timestamp_ms <= outage.floor_ms);
        wires.drain(..known);
        outage.closed |= known > 0;
        let first = wires.first().filter(|_| !outage.closed);
        let gap = first.map(|wire| FeedGap {
            from_ms: outage.floor_ms,
            to_ms: wire.timestamp_ms,
        });
        outage.closed |= gap.is_some();
        (gap, wires)
    }

    /// Mark a stretch of `symbol` nothing recorded, for its tabs and for one
    /// that joins later.
    pub(super) fn mark_gap(&mut self, symbol: &str, gap: FeedGap) {
        self.tape_cache.gap(symbol, gap);
        let continuity = FeedContinuity::unrecorded(gap);
        for sub in (self.subscribers.values_mut()).filter(|sub| sub.symbol == symbol) {
            sub.tape.send(symbol, FeedEvent::Continuity(continuity));
        }
    }

    /// Live prints, which end the seam a restart left.
    pub(super) fn live_prints(
        &mut self,
        symbol: &str,
        wires: Vec<PluginTradeWire>,
    ) -> Vec<PluginTradeWire> {
        let (gap, wires) = self.past_outage(symbol, wires);
        if let Some(gap) = gap {
            self.mark_gap(symbol, gap);
        }
        if !wires.is_empty() {
            self.outages.remove(symbol);
        }
        wires
    }

    /// The session is over: its process gone, its requests answered empty,
    /// and what the tabs hold marked as ending here.
    async fn lose_session(&mut self, reason: &str) {
        if let Some(link) = &self.link {
            self.restarts.ended(link.since.elapsed(), link.delivered);
        }
        self.shutdown_session().await;
        debug!(plugin_id = %self.plugin_id, reason, "plugin session is over");
        let dropped = self.dropped(reason);
        for sub in self.subscribers.values() {
            let _ = sub.notices_tx.try_send(dropped.clone());
        }
        self.tape_cache.connected(None, false);
        for symbol in self.tape_refcounts.keys() {
            if let Some(floor_ms) = self.tape_cache.newest_ms(symbol) {
                let outage = Outage {
                    floor_ms,
                    refilled_ms: floor_ms,
                    closed: false,
                };
                self.outages.insert(symbol.clone(), outage);
            }
        }
        self.cached_books.clear();
        for sub in self.subscribers.values_mut().filter(|sub| sub.book_enabled) {
            sub.book_synchronized = false;
            sub.book_needs_resync = false;
            let _ = sub.book_tx.try_send(DepthEvent::Status {
                symbol: sub.symbol.clone(),
                generation: sub.book_generation,
                status: DepthStatus::Disconnected {
                    error_class: "plugin_stopped",
                },
            });
        }
        for (_req_id, (sub_id, interval_ms)) in std::mem::take(&mut self.pending_ohlcv) {
            if let Some(sub) = self.subscribers.get(&sub_id) {
                sub.tape.pass(FeedEvent::OhlcvHistory {
                    interval_ms,
                    bars: Vec::new(),
                    slice: OhlcvSlice::Last { complete: false },
                });
            }
        }
        for (_req_id, sub_id) in std::mem::take(&mut self.pending_load_older) {
            if let Some(sub) = self.subscribers.get(&sub_id) {
                sub.tape.pass(FeedEvent::HistoryPrepended(Vec::new()));
            }
        }
    }
}
