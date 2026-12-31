//! What the hub does about lines it cannot read: it tells the chart what may be
//! missing, asks the plugin for what can be sent again, and says so once.

use super::{
    DepthEvent, DepthResyncReason, DepthStatus, FeedContinuity, FeedEvent, FeedGap,
    HostToPluginMsg, HubActor, OhlcvSlice, PluginNotice, Trade, warn,
};
use crate::unread::{Lost, Unread};

/// How often a book is asked for again while no whole image of it arrives.
const BOOK_ASKS: u8 = 3;
/// How many different causes are told in one session.
const MOST_CAUSES: usize = 16;

impl HubActor {
    /// Drop the line, mark what it may have cost and count it. Returns why the
    /// session cannot go on, when it cannot.
    pub(super) async fn drop_line(&mut self, unread: Unread, bytes: String) -> Option<String> {
        let ends = self.health.dropped(unread.lost);
        self.say_once(&unread, &bytes);
        let symbol = unread.symbol.as_deref();
        let lost = unread.lost;
        if matches!(lost, Lost::Tape | Lost::Anything) {
            for symbol in named(symbol, &self.tape_refcounts) {
                self.lose_tape(&symbol);
            }
        }
        if matches!(lost, Lost::Book | Lost::Anything) {
            for symbol in named(symbol, &self.book_refcounts) {
                let is_image = unread.kind.as_deref() == Some("book_snapshot");
                self.renew_book(symbol, is_image).await;
            }
        }
        if matches!(lost, Lost::Candles | Lost::Anything) {
            self.end_candles(symbol, unread.request_id);
        }
        if matches!(lost, Lost::OlderPage | Lost::Anything) {
            self.end_older_pages(symbol, unread.request_id);
        }
        ends
    }

    /// Prints of `symbol` may be gone. With a print heard, the gap is told when
    /// the next one gives it a far side; without one, at once and unbounded.
    fn lose_tape(&mut self, symbol: &str) {
        // Dropped anyway until the `pong`: it was of an earlier subscription.
        if matches!(self.ended_tapes.get(symbol), Some(Some(_))) {
            return;
        }
        match self.newest_print_ms.get(symbol) {
            Some(&from_ms) => _ = self.owed_gaps.entry(symbol.to_owned()).or_insert(from_ms),
            None => self.tell_unbounded_loss(symbol),
        }
    }

    pub(super) fn tell_unbounded_loss(&mut self, symbol: &str) {
        let continuity = FeedContinuity {
            gap: None,
            missing_messages: None,
            non_monotonic: false,
        };
        for sub in self.subscribers.values_mut() {
            if sub.symbol == symbol {
                sub.tape.send(symbol, FeedEvent::Continuity(continuity));
            }
        }
    }

    /// Mark `continuity` in `symbol`'s tape, for tabs that join too.
    pub(super) fn tell_gap(&mut self, symbol: &str, continuity: FeedContinuity) {
        self.tape_cache.gap(symbol, continuity);
        for sub in self.subscribers.values_mut() {
            if sub.symbol == symbol {
                sub.tape.send(symbol, FeedEvent::Continuity(continuity));
            }
        }
    }

    /// Ahead of `trades`, tell the gap owed since the last print before them.
    pub(super) fn tell_owed_gap(&mut self, symbol: &str, trades: &[Trade]) {
        let Some(first) = trades.iter().map(|trade| trade.timestamp_ms).min() else {
            return;
        };
        if let Some(from_ms) = self.owed_gaps.remove(symbol) {
            let to_ms = first.max(from_ms);
            let gap = FeedGap { from_ms, to_ms };
            self.tell_gap(symbol, FeedContinuity::unrecorded(gap));
        }
        // A print still on the wire after its last tab left was heard by nobody.
        if !self.tape_refcounts.contains_key(symbol) {
            return;
        }
        let newest = trades.iter().map(|trade| trade.timestamp_ms).max();
        let kept = self
            .newest_print_ms
            .entry(symbol.to_owned())
            .or_insert(first);
        *kept = newest.map_or(*kept, |newest| newest.max(*kept));
    }

    /// The book kept may be wrong: say so, forget it and ask for a whole one.
    async fn renew_book(&mut self, symbol: String, lost_image: bool) {
        let reason = DepthResyncReason::SourceRestarted {
            cause: "plugin_line_unread",
        };
        self.forget_book(&symbol, &DepthStatus::Resyncing { reason });
        let asked = self.book_asks.entry(symbol.clone()).or_insert(0);
        if (*asked > 0 && !lost_image) || *asked >= BOOK_ASKS {
            return;
        }
        *asked += 1;
        for msg in [
            HostToPluginMsg::UnsubscribeBook {
                symbol: symbol.clone(),
            },
            HostToPluginMsg::SubscribeBook {
                symbol,
                depth: None,
            },
        ] {
            let _ = self.writer.send(&msg).await;
        }
    }

    /// Forget the book kept for `symbol` and tell its tabs why; only a whole
    /// image brings it back.
    pub(super) fn forget_book(&mut self, symbol: &str, status: &DepthStatus) {
        self.cached_books.remove(symbol);
        for sub in self.subscribers.values_mut() {
            if sub.symbol == symbol && sub.book_enabled {
                sub.book_synchronized = false;
                sub.book_needs_resync = false;
                let _ = sub.book_tx.try_send(DepthEvent::Status {
                    symbol: symbol.to_owned(),
                    generation: sub.book_generation,
                    status: status.clone(),
                });
            }
        }
    }

    /// Answer the candle requests the line may have answered as incomplete.
    pub(super) fn end_candles(&mut self, symbol: Option<&str>, request_id: Option<u64>) {
        let subscribers = &self.subscribers;
        self.pending_ohlcv.retain(|id, (sub_id, interval_ms)| {
            let sub = subscribers.get(sub_id);
            let is_other = request_id.is_some_and(|named| named != *id)
                || symbol.is_some_and(|named| sub.is_some_and(|sub| sub.symbol != named));
            if !is_other && let Some(sub) = sub {
                sub.tape.pass(FeedEvent::OhlcvHistory {
                    interval_ms: *interval_ms,
                    bars: Vec::new(),
                    slice: OhlcvSlice::Last { complete: false },
                });
            }
            is_other
        });
    }

    /// Answer the older pages the line may have answered as empty.
    pub(super) fn end_older_pages(&mut self, symbol: Option<&str>, request_id: Option<u64>) {
        let subscribers = &self.subscribers;
        self.pending_load_older.retain(|id, (sub_id, ..)| {
            let sub = subscribers.get(sub_id);
            let is_other = request_id.is_some_and(|named| named != *id)
                || symbol.is_some_and(|named| sub.is_some_and(|sub| sub.symbol != named));
            if !is_other && let Some(sub) = sub {
                sub.tape.pass(FeedEvent::HistoryPrepended(Vec::new()));
            }
            is_other
        });
    }

    /// Log and show each cause once: its type and size, never its content.
    fn say_once(&mut self, unread: &Unread, bytes: &str) {
        let is_unknown = unread.lost == Lost::Unknown;
        let kind = unread.kind.clone().unwrap_or_default();
        if self.causes_told.len() >= MOST_CAUSES
            || !self.causes_told.insert((is_unknown, kind.clone()))
        {
            return;
        }
        warn!(plugin_id = %self.plugin_id, kind, bytes, is_unknown, "dropped a line of the plugin");
        let plugin = &self.plugin_id;
        let what = if kind.is_empty() {
            format!("A line of {bytes} bytes")
        } else {
            format!("A '{kind}' line of {bytes} bytes")
        };
        let (headline, next_step) = if is_unknown {
            (
                format!("Plugin '{plugin}' sends something this Quantick does not know"),
                format!("{what} is ignored. Update Quantick to use it."),
            )
        } else {
            (
                format!("Plugin '{plugin}' sent something Quantick cannot read"),
                format!(
                    "{what} was dropped, and the chart marks what may be missing. \
                     Check that the plugin and Quantick are up to date."
                ),
            )
        };
        let notice = PluginNotice::Attention {
            headline,
            next_step,
            unlisted: None,
        };
        for sub in self.subscribers.values() {
            let _ = sub.notices_tx.try_send(notice.clone());
        }
    }
}

/// The symbols a line may be of: the one it names, else every one subscribed.
fn named(
    symbol: Option<&str>,
    subscribed: &std::collections::BTreeMap<String, usize>,
) -> Vec<String> {
    subscribed
        .keys()
        .filter(|key| symbol.is_none_or(|symbol| symbol == key.as_str()))
        .cloned()
        .collect()
}
