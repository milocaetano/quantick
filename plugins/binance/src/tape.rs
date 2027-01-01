//! One symbol's tape: recent history over REST while the live stream starts,
//! the hole between the two closed by aggregate id, then the stream, with its
//! holes labelled. Older pages are read between live prints.

use std::collections::BTreeMap;
use std::time::Duration;

use quantick_plugin_protocol::{
    PluginCapabilitiesWire, PluginDataMode, PluginNoticeLevel, PluginToHostMsg, PluginTradeWire,
};
use tokio::sync::mpsc::{self, UnboundedReceiver, UnboundedSender};
use tokio::sync::watch;
use tracing::{error, info, warn};

use crate::CAPABILITIES;
use crate::admission::{RecentTradeIds, TradeAdmission};
use crate::backfill::{
    BinanceHttp, FeedError, MAX_PAGE_LIMIT, backfill_before_with_boundary, backfill_with_boundary,
    fetch_missing,
};
use crate::backoff::Backoff;
use crate::continuity::{Continuity, Gap};
use crate::outbound::Outbound;
use crate::reconnect::run_with_reconnect;
use crate::wire::Trade;

/// Prints the chart opens on: nine request pages, which weigh 36 of the 6,000
/// a minute Spot allows, and 180 of the 2,400 USD-M does.
pub const OPENING_PRINTS: usize = 9 * MAX_PAGE_LIMIT as usize;

/// Prints of one frame: about 2.5 MB, under the host's 4 MiB line.
pub const PRINTS_PER_FRAME: usize = 20_000;

/// Live prints waiting together go out as one batch of at most this many.
const BATCH_PRINTS: usize = 2_000;

const LIVE_CHANNEL: usize = 4_096;

/// One `load_older`, and which try this is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Older {
    pub request_id: u64,
    pub before_ms: i64,
    pub count: usize,
    pub attempt: u32,
}

/// The venue a tape reads.
pub struct TapeSource {
    pub http: BinanceHttp,
    pub url: String,
    pub backoff: Backoff,
    /// Read silence after which the trade socket is reconnected.
    pub idle_timeout: Duration,
}

struct Tape {
    symbol: String,
    http: BinanceHttp,
    out: Outbound,
    retry: UnboundedSender<Older>,
    continuity: Continuity,
    admission: RecentTradeIds,
    /// The venue's id of the oldest print sent, per the time it is stamped;
    /// `None` once two ids were sent for one time.
    cursors: BTreeMap<i64, Option<u64>>,
    /// The venue retains nothing older than what was sent.
    retention_reached: bool,
    ever_connected: bool,
    /// No live print has followed the opening history yet.
    opening: bool,
    /// What `batch` holds traded before the live stream was heard.
    recovering: bool,
}

fn capabilities(retention_reached: bool) -> PluginCapabilitiesWire {
    PluginCapabilitiesWire {
        history_retention_reached: retention_reached,
        ..CAPABILITIES
    }
}

/// `trades` in frames of at most `size`, a millisecond never split unless it
/// fills a frame by itself.
#[must_use]
pub fn frames(trades: &[Trade], size: usize) -> Vec<&[Trade]> {
    let mut frames = Vec::new();
    let mut rest = trades;
    while rest.len() > size {
        let mut end = size;
        while end > 1 && rest[end - 1].timestamp_ms == rest[end].timestamp_ms {
            end -= 1;
        }
        // The whole frame is one millisecond: it has to be split.
        if rest[end - 1].timestamp_ms == rest[end].timestamp_ms {
            end = size;
        }
        let (frame, after) = rest.split_at(end);
        frames.push(frame);
        rest = after;
    }
    frames.push(rest);
    frames
}

fn wires(trades: &[Trade]) -> Vec<PluginTradeWire> {
    trades.iter().map(Trade::wire).collect()
}

/// Stream `symbol` until quantick stops listening or the task is dropped.
/// `asked` is the host's `backfill_count`.
pub async fn run(
    symbol: String,
    asked: usize,
    source: TapeSource,
    out: Outbound,
    mut older: UnboundedReceiver<Older>,
    retry: UnboundedSender<Older>,
) {
    let TapeSource {
        http,
        url,
        backoff,
        idle_timeout,
    } = source;
    // The live stream starts beside the history pages and waits in its
    // channel, so little or nothing trades unheard between the two.
    let (live_tx, mut live) = mpsc::channel(LIVE_CHANNEL);
    let (connected_tx, mut connected) = watch::channel(false);
    let stream = crate::outbound::Task(tokio::spawn(async move {
        run_with_reconnect(&url, &live_tx, &connected_tx, backoff, idle_timeout).await;
    }));
    let mut tape = Tape {
        symbol,
        http,
        out,
        retry,
        continuity: Continuity::default(),
        admission: RecentTradeIds::default(),
        cursors: BTreeMap::new(),
        retention_reached: false,
        ever_connected: false,
        opening: true,
        recovering: false,
    };
    if tape.open(asked.max(OPENING_PRINTS)).await.is_none() {
        return;
    }
    loop {
        // Older pages before prints: the trader is waiting on them.
        let sent = tokio::select! {
            biased;
            changed = connected.changed() => match changed {
                Ok(()) => {
                    let up = *connected.borrow_and_update();
                    tape.link(up).await
                }
                Err(_) => None,
            },
            Some(request) = older.recv() => tape.load_older(request).await,
            trade = live.recv() => match trade {
                Some(first) => {
                    let mut waiting = vec![first];
                    while waiting.len() < BATCH_PRINTS
                        && let Ok(next) = live.try_recv()
                    {
                        waiting.push(next);
                    }
                    tape.on_live(waiting).await
                }
                None => None,
            },
        };
        if sent.is_none() {
            break;
        }
    }
    drop(stream);
}

impl Tape {
    async fn capabilities(&self) -> Option<()> {
        self.out
            .send(PluginToHostMsg::SymbolCapabilities {
                symbol: self.symbol.clone(),
                data_mode: PluginDataMode::Unknown,
                capabilities: capabilities(self.retention_reached),
            })
            .await
    }

    async fn backfill_frames(&self, trades: &[Trade], size: usize) -> Option<()> {
        let frames = frames(trades, size);
        let last = frames.len() - 1;
        for (at, frame) in frames.into_iter().enumerate() {
            self.out
                .send(PluginToHostMsg::TapeBackfill {
                    symbol: self.symbol.clone(),
                    trades: wires(frame),
                    complete: at == last,
                })
                .await?;
        }
        Some(())
    }

    async fn gap(&self, gap: Gap) -> Option<()> {
        self.out
            .send(PluginToHostMsg::TapeGap {
                symbol: self.symbol.clone(),
                from_ms: gap.from_ms,
                to_ms: gap.to_ms,
                missing_messages: Some(gap.missing),
                non_monotonic: gap.non_monotonic,
            })
            .await
    }

    fn remember(&mut self, oldest: Option<&Trade>) {
        if let Some(trade) = oldest {
            let id = self
                .cursors
                .entry(trade.timestamp_ms)
                .or_insert(Some(trade.agg_id));
            if *id != Some(trade.agg_id) {
                *id = None;
            }
        }
    }

    /// The opening history. A failed read opens the chart on live prints only.
    async fn open(&mut self, target: usize) -> Option<()> {
        let trades = match backfill_with_boundary(&self.http, &self.symbol, target).await {
            Ok(batch) => {
                self.retention_reached = batch.retention_limited;
                batch.trades
            }
            Err(error) => {
                error!(symbol = self.symbol, %error, "backfill failed; continuing to live only");
                Vec::new()
            }
        };
        for trade in &trades {
            self.admission.observe(trade.agg_id);
            // The history pages hold no holes: they are asked by id.
            self.continuity.observe(trade);
        }
        info!(
            symbol = self.symbol,
            count = trades.len(),
            target,
            "backfill ready"
        );
        self.remember(trades.first());
        self.capabilities().await?;
        self.backfill_frames(&trades, PRINTS_PER_FRAME).await
    }

    async fn link(&mut self, up: bool) -> Option<()> {
        self.ever_connected |= up;
        let (level, headline) = match (up, self.ever_connected) {
            (true, _) => (PluginNoticeLevel::Connected, None),
            (false, true) => (
                PluginNoticeLevel::Reconnecting,
                Some("Binance disconnected — reconnecting"),
            ),
            (false, false) => (PluginNoticeLevel::Working, Some("connecting to Binance")),
        };
        self.out
            .notice(level, &self.symbol, headline.map(str::to_owned))
            .await
    }

    /// What traded between the opening history and `next`, the first live
    /// print past it, fetched by id. What the venue does not return stays
    /// missing, and the print after it marks it as a gap.
    async fn opening_hole(&self, next: &Trade) -> Vec<Trade> {
        let missing = self.continuity.missing_before(next);
        let Some(missing) = missing.filter(|ids| ids.end - ids.start <= OPENING_PRINTS as u64)
        else {
            return Vec::new();
        };
        let trades = fetch_missing(&self.http, &self.symbol, missing.clone()).await;
        info!(
            symbol = self.symbol,
            from = missing.start,
            to = missing.end,
            fetched = trades.len(),
            "opening hole read"
        );
        trades
    }

    async fn batch(&self, batch: &mut Vec<Trade>) -> Option<()> {
        let symbol = self.symbol.clone();
        let message = match batch.as_slice() {
            [] => return Some(()),
            held if self.recovering => PluginToHostMsg::RecoveredTrades {
                symbol,
                trades: wires(held),
            },
            [one] => PluginToHostMsg::Trade {
                symbol,
                trade: one.wire(),
            },
            many => PluginToHostMsg::TradesBatch {
                symbol,
                trades: wires(many),
            },
        };
        batch.clear();
        self.out.send(message).await
    }

    /// Put the live executions on the tape, after what the opening missed.
    /// What it missed goes out first, as recovered prints: history to the
    /// chart, which no second backfill could be.
    async fn on_live(&mut self, trades: Vec<Trade>) -> Option<()> {
        let mut batch = Vec::with_capacity(trades.len());
        for trade in trades {
            if self.opening {
                if !self.continuity.is_newer(&trade) {
                    // The stream started before the history was read: this
                    // print is held already, or older than the chart.
                    continue;
                }
                self.opening = false;
                self.recovering = true;
                for recovered in self.opening_hole(&trade).await {
                    self.put(recovered, &mut batch).await?;
                }
                self.batch(&mut batch).await?;
                self.recovering = false;
            }
            self.put(trade, &mut batch).await?;
        }
        self.batch(&mut batch).await
    }

    /// Add one execution to `batch`, unless the session already holds it or
    /// cannot tell, sending what waits before any hole it shows.
    async fn put(&mut self, trade: Trade, batch: &mut Vec<Trade>) -> Option<()> {
        let admission = self.admission.observe(trade.agg_id);
        if let Some(gap) = self.continuity.observe(&trade) {
            self.batch(batch).await?;
            self.gap(gap).await?;
        }
        match admission {
            TradeAdmission::Accept => batch.push(trade),
            TradeAdmission::Duplicate => {}
            TradeAdmission::TooOld => warn!(
                symbol = self.symbol,
                agg_id = trade.agg_id,
                "old execution not admitted: duplicate status cannot be verified"
            ),
        }
        if batch.len() >= BATCH_PRINTS {
            self.batch(batch).await?;
        }
        Some(())
    }

    /// The id the page before `before_ms` ends under, and whether it is the id
    /// of a print the chart holds; `None` when the venue has nothing older.
    async fn page_end(&self, before_ms: i64) -> Result<Option<(u64, bool)>, FeedError> {
        if let Some(Some(id)) = self.cursors.get(&before_ms) {
            return Ok(Some((*id, true)));
        }
        let last = self
            .http
            .last_id_until(&self.symbol, before_ms.saturating_sub(1))
            .await?;
        Ok(last.map(|id| (id + 1, false)))
    }

    async fn older_page(&mut self, request: Older) -> Result<(Vec<Trade>, bool), FeedError> {
        let Some((before_id, by_id)) = self.page_end(request.before_ms).await? else {
            return Ok((Vec::new(), false));
        };
        let count = request.count.min(PRINTS_PER_FRAME);
        let batch =
            backfill_before_with_boundary(&self.http, &self.symbol, before_id, count).await?;
        self.retention_reached = batch.retention_limited;
        Ok((batch.trades, by_id))
    }

    /// Answer one `load_older`. While the venue asks for a short silence the
    /// answer waits it out: an empty page then would end a history run.
    async fn load_older(&mut self, request: Older) -> Option<()> {
        let held = self.retention_reached;
        let (trades, by_trade_id) = if held {
            (Vec::new(), false)
        } else {
            match self.older_page(request).await {
                Ok(page) => page,
                Err(error) => {
                    if let Some(wait) = error.retry_wait(request.attempt) {
                        let (retry, again) = (self.retry.clone(), request.attempt + 1);
                        tokio::spawn(async move {
                            tokio::time::sleep(wait).await;
                            let _ = retry.send(Older {
                                attempt: again,
                                ..request
                            });
                        });
                        return Some(());
                    }
                    if error == FeedError::HistoryExpired {
                        self.retention_reached = true;
                    } else {
                        error!(symbol = self.symbol, %error, "load older failed");
                    }
                    (Vec::new(), false)
                }
            }
        };
        self.remember(trades.first());
        // Said before the page that reached the limit, so the run ends on it.
        if self.retention_reached && !held {
            self.capabilities().await?;
        }
        self.out
            .send(PluginToHostMsg::HistoryPrepended {
                request_id: request.request_id,
                symbol: self.symbol.clone(),
                trades: wires(&trades),
                exhausted: self.retention_reached,
                by_trade_id,
            })
            .await
    }
}

#[cfg(test)]
#[path = "tape_tests.rs"]
mod tape_tests;
