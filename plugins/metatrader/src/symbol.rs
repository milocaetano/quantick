//! One symbol's session as pure state: what each event of the bridge listener,
//! and each request of quantick, puts on the wire. No socket and no clock.
//!
//! Rules it owns, each as the built-in feed has them or stricter:
//!
//! - A history block that arrives before any print is `tape_backfill`. A later
//!   one comes from a bridge that reconnected: what it holds past the newest print
//!   sent is **not** replayed as live (it would fill orders and ring alarms), it
//!   is `recovered_trades`. A block that starts after that print leaves a hole,
//!   marked as a `tape_gap`.
//! - The opening slices that follow the block cannot be prepended unasked, so
//!   they are held and answer *load older*.
//! - A *load older* is answered exactly once.

use std::collections::BTreeMap;

use quantick_engine::{Bar, Trade};
use quantick_feed_mt5::session::SeqAnomaly;
use quantick_feed_mt5::{
    BookCaptureSwitch, HistoryPager, Mt5Event, Mt5Status, Settlement, TapeKind,
};
use quantick_orderbook::{BookCoverage, DepthEvent, DepthStatus};
use quantick_plugin_kit::candles::CandleRequest;
use quantick_plugin_kit::session::{notice, quote};
use quantick_plugin_protocol::{
    Decimal, PluginBookCoverage, PluginCapabilitiesWire, PluginDataMode, PluginNoticeLevel,
    PluginToHostMsg,
};

use crate::wire;

/// The most prints one `history_prepended` carries: it is one line.
pub const PAGE_PRINTS: usize = 20_000;

/// The chart's newest print, and how many of its millisecond were sent.
#[derive(Debug, Clone, Copy)]
struct Newest {
    ms: i64,
    held: usize,
}

/// See the module.
pub struct Symbol {
    name: String,
    /// Read by the bridge listener of this symbol.
    pub book_capture: BookCaptureSwitch,
    /// Read by the bridge listener of this symbol.
    pub pager: HistoryPager,
    connected: bool,
    capabilities: PluginCapabilitiesWire,
    /// This bridge session is not the first one of the chart.
    resumed: bool,
    newest: Option<Newest>,
    /// Prints at the newest millisecond, and before it, a resumed session's
    /// live tape may still repeat.
    repeats: Option<Newest>,
    /// Opening slices, each ascending and older than the one before it.
    older: Vec<Vec<Trade>>,
    /// Slices still to come.
    slices_owed: bool,
    /// How far back the bridge said its searches reached.
    searched_to_ms: Option<i64>,
    /// The request the bridge is answering.
    page_request: Option<u64>,
    candles: BTreeMap<i64, (Vec<Bar>, bool)>,
    /// The tick size last said.
    tick_size: Option<Decimal>,
    /// A book image was published since the last `book_down`.
    book_up: bool,
}

impl Symbol {
    #[must_use]
    pub fn new(name: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            book_capture: BookCaptureSwitch::new(),
            pager: HistoryPager::new(),
            connected: false,
            capabilities: PluginCapabilitiesWire::default(),
            resumed: false,
            newest: None,
            repeats: None,
            older: Vec::new(),
            slices_owed: false,
            searched_to_ms: None,
            page_request: None,
            candles: BTreeMap::new(),
            tick_size: None,
            book_up: false,
        }
    }

    /// What one event of the listener puts on the wire.
    pub fn on_event(&mut self, event: Mt5Event) -> Vec<PluginToHostMsg> {
        match event {
            Mt5Event::Status(status) => self.on_status(status),
            Mt5Event::Backfilled(block) => self.on_block(&block),
            Mt5Event::OpeningPage { trades, remaining } => {
                // A reconnect sends the session's slices again: the chart holds
                // what they cover, or has it marked as a gap.
                if !self.resumed && !trades.is_empty() {
                    self.older.push(trades);
                }
                self.slices_owed = remaining != Some(0);
                Vec::new()
            }
            Mt5Event::Live(trade) => self.on_live(&trade),
            Mt5Event::DealCounter(sample) => vec![PluginToHostMsg::DealCounter {
                symbol: self.name.clone(),
                timestamp_ms: sample.time_ms,
                deals: sample.session_deals,
            }],
            Mt5Event::SequenceAnomaly {
                anomaly,
                from_ms,
                to_ms,
            } => vec![self.sequence(anomaly, from_ms, to_ms)],
            Mt5Event::Depth(event) => self.on_depth(event),
            Mt5Event::Rates {
                interval_ms,
                bars,
                partial,
            } => {
                self.candles.insert(interval_ms, (bars, !partial));
                self.capabilities.ohlcv_history = true;
                vec![self.symbol_capabilities()]
            }
            Mt5Event::HistoryPage {
                trades,
                exhausted,
                scanned_to_utc_ms,
            } => self.on_page(&trades, exhausted, scanned_to_utc_ms),
            Mt5Event::SessionBusy { advice, .. } => vec![wire::attention(
                Some(&self.name),
                format!(
                    "another MetaTrader bridge tried to use {}'s port",
                    self.name
                ),
                Some(advice),
            )],
            // The protocol cannot withdraw one, so a reading without a price
            // says nothing.
            Mt5Event::Settlement(reading) => (reading.into_iter())
                .map(|settled| self.settlement(settled))
                .collect(),
            // The protocol has no field for it yet.
            Mt5Event::Latency(_) => Vec::new(),
        }
    }

    /// A settlement as the reference over the window the listener gave it.
    fn settlement(&self, settled: Settlement) -> PluginToHostMsg {
        PluginToHostMsg::QuoteReference {
            symbol: self.name.clone(),
            timestamp_ms: settled.from_ms,
            prev_close: Some(settled.price),
            open: None,
            high: None,
            low: None,
            last: None,
            tick_size: None,
            data_mode: PluginDataMode::Unknown,
            day_open: None,
            valid_from_ms: Some(settled.from_ms),
            valid_until_ms: Some(settled.until_ms),
        }
    }

    /// The protocol's `load_older`.
    pub fn load_older(
        &mut self,
        request_id: u64,
        before_ms: i64,
        count: usize,
    ) -> Vec<PluginToHostMsg> {
        let count = count.min(PAGE_PRINTS);
        if self
            .older
            .iter()
            .flatten()
            .any(|t| t.timestamp_ms < before_ms)
        {
            let page = self.held_page(before_ms, count);
            return vec![self.prepended(request_id, &page)];
        }
        let from = self
            .searched_to_ms
            .map_or(before_ms, |to| to.min(before_ms));
        let asked = self.connected
            && !self.slices_owed
            && self.page_request.is_none()
            && self.pager.request(count as u64, from);
        if asked {
            self.page_request = Some(request_id);
            Vec::new()
        } else {
            vec![self.prepended(request_id, &[])]
        }
    }

    /// The protocol's `fetch_ohlcv` from what the bridge pushed, for when the
    /// terminal cannot be read: the block at the asked interval, else the
    /// finest one held.
    #[must_use]
    pub fn candles(&self, mut request: CandleRequest) -> Vec<PluginToHostMsg> {
        let held = (self.candles.get_key_value(&request.interval_ms))
            .filter(|(_, (bars, _))| !bars.is_empty())
            .or_else(|| self.candles.first_key_value());
        let Some((&interval_ms, (bars, complete))) = held else {
            return vec![request.frame(Vec::new(), true, false)];
        };
        request.interval_ms = interval_ms;
        let before_ms = request.before_ms.unwrap_or(i64::MAX);
        let candles: Vec<_> = (bars.iter())
            .filter(|bar| bar.open_time < before_ms)
            .map(|bar| wire::candle(bar, interval_ms))
            .collect();
        request.frames(&candles, true, *complete)
    }

    fn on_status(&mut self, status: Mt5Status) -> Vec<PluginToHostMsg> {
        match status {
            Mt5Status::Waiting { addr } => vec![notice(
                PluginNoticeLevel::Working,
                &self.name,
                Some(format!("waiting for a MetaTrader bridge on {addr}")),
            )],
            Mt5Status::Connected {
                tape,
                book_levels,
                history_paging,
                deal_counter,
                ..
            } => {
                self.connected = true;
                self.resumed = self.newest.is_some();
                self.searched_to_ms = None;
                self.capabilities = PluginCapabilitiesWire {
                    book_capture: book_levels.is_some(),
                    history_paging,
                    traded_volume: tape == TapeKind::Trades,
                    deal_counter,
                    ohlcv_history: true,
                    ..PluginCapabilitiesWire::default()
                };
                vec![self.symbol_capabilities()]
            }
            Mt5Status::Lost { .. } => {
                self.connected = false;
                self.slices_owed = false;
                let mut out = vec![notice(
                    PluginNoticeLevel::Reconnecting,
                    &self.name,
                    Some("the MetaTrader bridge disconnected — reconnecting".to_owned()),
                )];
                out.extend(self.book_down(false));
                // One asked for as the session ended has nobody to answer it.
                if let Some(request_id) = self.page_request.take() {
                    out.push(self.prepended(request_id, &[]));
                }
                out
            }
        }
    }

    fn on_block(&mut self, block: &[Trade]) -> Vec<PluginToHostMsg> {
        let mut out = match self.newest {
            None => {
                for trade in block {
                    self.sent(trade.timestamp_ms);
                }
                wire::backfill(&self.name, block)
            }
            Some(seam) => self.resume(block, seam),
        };
        out.push(notice(PluginNoticeLevel::Connected, &self.name, None));
        out
    }

    /// A reconnected bridge's history over a chart that holds prints.
    fn resume(&mut self, block: &[Trade], seam: Newest) -> Vec<PluginToHostMsg> {
        let mut held = seam.held;
        let unseen: Vec<Trade> = (block.iter())
            .filter(|trade| {
                let repeat = trade.timestamp_ms == seam.ms && held > 0;
                held -= usize::from(repeat);
                !repeat && trade.timestamp_ms >= seam.ms
            })
            .cloned()
            .collect();
        if unseen.is_empty() {
            // Nothing new in it: the live tape may still repeat what was sent.
            self.repeats = Some(Newest { ms: seam.ms, held });
            return Vec::new();
        }
        self.repeats = None;
        for trade in &unseen {
            self.sent(trade.timestamp_ms);
        }
        let mut out = Vec::new();
        if let Some(first) = block.first().filter(|t| t.timestamp_ms > seam.ms) {
            out.push(PluginToHostMsg::TapeGap {
                symbol: self.name.clone(),
                from_ms: seam.ms,
                to_ms: first.timestamp_ms,
                missing_messages: None,
                non_monotonic: false,
            });
        }
        out.extend(wire::recovered(&self.name, &unseen));
        out
    }

    fn on_live(&mut self, trade: &Trade) -> Vec<PluginToHostMsg> {
        if let Some(seam) = self.repeats.as_mut() {
            if trade.timestamp_ms < seam.ms {
                return Vec::new();
            }
            if trade.timestamp_ms == seam.ms && seam.held > 0 {
                seam.held -= 1;
                return Vec::new();
            }
            self.repeats = None;
        }
        self.sent(trade.timestamp_ms);
        vec![PluginToHostMsg::TradesBatch {
            symbol: self.name.clone(),
            trades: vec![wire::trade(trade)],
        }]
    }

    fn sent(&mut self, ms: i64) {
        match self.newest.as_mut() {
            Some(newest) if ms < newest.ms => {}
            Some(newest) if ms == newest.ms => newest.held += 1,
            _ => self.newest = Some(Newest { ms, held: 1 }),
        }
    }

    fn sequence(&self, anomaly: SeqAnomaly, from_ms: i64, to_ms: i64) -> PluginToHostMsg {
        let missing_messages = match anomaly {
            SeqAnomaly::Gap { missing, .. } => Some(missing),
            SeqAnomaly::NotMonotonic { .. } => None,
        };
        PluginToHostMsg::TapeGap {
            symbol: self.name.clone(),
            from_ms,
            to_ms,
            missing_messages,
            non_monotonic: missing_messages.is_none(),
        }
    }

    fn on_depth(&mut self, event: DepthEvent) -> Vec<PluginToHostMsg> {
        let symbol = self.name.clone();
        match event {
            DepthEvent::Snapshot {
                effective_at_ms,
                price_step,
                snapshot,
                ..
            } => {
                let mut out = Vec::new();
                // The host groups the book by the tick size it was last told.
                if let Some(tick) = price_step.filter(|tick| self.tick_size != Some(*tick)) {
                    self.tick_size = Some(tick);
                    out.push(quote(&self.name, 0, Some(tick), None));
                }
                let coverage = match snapshot.coverage() {
                    BookCoverage::Window { levels_per_side } => u32::try_from(levels_per_side)
                        .ok()
                        .map(PluginBookCoverage::Window),
                    BookCoverage::Limited { levels_per_side } => u32::try_from(levels_per_side)
                        .ok()
                        .map(PluginBookCoverage::Limited),
                    BookCoverage::Full => None,
                };
                self.book_up = true;
                out.push(PluginToHostMsg::BookSnapshot {
                    symbol,
                    timestamp_ms: effective_at_ms,
                    sequence: None,
                    bids: wire::levels(snapshot.bids()),
                    asks: wire::levels(snapshot.asks()),
                    coverage,
                });
                out
            }
            DepthEvent::Update {
                event_time_ms,
                delta,
                ..
            } => vec![PluginToHostMsg::BookDelta {
                symbol,
                timestamp_ms: event_time_ms,
                sequence: None,
                bids: wire::levels(delta.bids()),
                asks: wire::levels(delta.asks()),
            }],
            DepthEvent::Status { status, .. } => match status {
                DepthStatus::Disconnected { .. } => {
                    self.book_up = true;
                    self.book_down(false).into_iter().collect()
                }
                DepthStatus::Resyncing { .. } => self.book_down(true).into_iter().collect(),
                _ => Vec::new(),
            },
        }
    }

    fn book_down(&mut self, resyncing: bool) -> Option<PluginToHostMsg> {
        std::mem::take(&mut self.book_up).then(|| PluginToHostMsg::BookDown {
            symbol: self.name.clone(),
            resyncing,
        })
    }

    fn symbol_capabilities(&self) -> PluginToHostMsg {
        PluginToHostMsg::SymbolCapabilities {
            symbol: self.name.clone(),
            data_mode: PluginDataMode::Unknown,
            capabilities: self.capabilities,
        }
    }

    fn on_page(
        &mut self,
        trades: &[Trade],
        exhausted: bool,
        scanned_to_ms: Option<i64>,
    ) -> Vec<PluginToHostMsg> {
        let reached = scanned_to_ms
            .into_iter()
            .chain(trades.first().map(|t| t.timestamp_ms));
        self.searched_to_ms = reached.chain(self.searched_to_ms).min();
        let Some(request_id) = self.page_request.take() else {
            return Vec::new();
        };
        let mut out = Vec::new();
        if exhausted {
            self.capabilities.history_paging = false;
            self.capabilities.history_retention_reached = true;
            out.push(self.symbol_capabilities());
        }
        out.push(self.prepended(request_id, trades));
        out
    }

    /// The newest held prints before `before_ms`, about `count` of them and
    /// never part of a millisecond.
    fn held_page(&self, before_ms: i64, count: usize) -> Vec<Trade> {
        let mut page: Vec<Trade> = Vec::new();
        'slices: for slice in &self.older {
            let end = slice.partition_point(|t| t.timestamp_ms < before_ms);
            for trade in slice[..end].iter().rev() {
                let cut = page.len() >= count;
                if cut
                    && page
                        .last()
                        .is_some_and(|t| t.timestamp_ms != trade.timestamp_ms)
                {
                    break 'slices;
                }
                page.push(trade.clone());
            }
        }
        page.reverse();
        page
    }

    fn prepended(&self, request_id: u64, trades: &[Trade]) -> PluginToHostMsg {
        PluginToHostMsg::HistoryPrepended {
            request_id,
            symbol: self.name.clone(),
            trades: wire::trades(trades),
            exhausted: self.capabilities.history_retention_reached,
            by_trade_id: false,
        }
    }
}

#[cfg(test)]
#[path = "symbol_tests.rs"]
mod symbol_tests;
