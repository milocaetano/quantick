//! The decoder's values as the protocol's. Nothing is decided here.

use quantick_engine::{Bar, Side, Trade};
use quantick_orderbook::BookLevel;
use quantick_plugin_protocol::{
    PluginBookLevelWire, PluginCandleWire, PluginNoticeLevel, PluginToHostMsg, PluginTradeSide,
    PluginTradeWire,
};

/// Prints of one frame, well under the host's line limit.
pub const PRINTS_PER_FRAME: usize = 10_000;

pub(crate) fn trade(trade: &Trade) -> PluginTradeWire {
    PluginTradeWire {
        timestamp_ms: trade.timestamp_ms,
        price: trade.price,
        quantity: trade.quantity,
        side: match trade.side {
            Side::Buy => PluginTradeSide::Buy,
            Side::Sell => PluginTradeSide::Sell,
        },
        // The bridge's ids restart each session; the host numbers prints.
        trade_id: None,
        deal_count: None,
    }
}

pub(crate) fn trades(trades: &[Trade]) -> Vec<PluginTradeWire> {
    trades.iter().map(trade).collect()
}

pub(crate) fn candle(bar: &Bar, interval_ms: i64) -> PluginCandleWire {
    PluginCandleWire {
        open_time_ms: bar.open_time,
        close_time_ms: bar.open_time.saturating_add(interval_ms - 1),
        open: bar.open,
        high: bar.high,
        low: bar.low,
        close: bar.close,
        volume: bar.volume(),
        buy_volume: Some(bar.buy_volume),
        sell_volume: Some(bar.sell_volume),
        trade_count: Some(bar.trade_count),
    }
}

pub(crate) fn levels<'a>(
    levels: impl IntoIterator<Item = &'a BookLevel>,
) -> Vec<PluginBookLevelWire> {
    levels
        .into_iter()
        .map(|level| PluginBookLevelWire {
            price: level.price(),
            quantity: level.quantity(),
        })
        .collect()
}

/// `prints` as the opening history: frames that never split a millisecond, the
/// last one saying it is whole. Empty history is one empty, whole frame.
pub(crate) fn backfill(symbol: &str, prints: &[Trade]) -> Vec<PluginToHostMsg> {
    let mut frames = Vec::new();
    let mut rest = prints;
    loop {
        let mut end = rest.len().min(PRINTS_PER_FRAME);
        while end < rest.len() && rest[end].timestamp_ms == rest[end - 1].timestamp_ms {
            end += 1;
        }
        let (frame, after) = rest.split_at(end);
        rest = after;
        frames.push(PluginToHostMsg::TapeBackfill {
            symbol: symbol.to_owned(),
            trades: trades(frame),
            complete: rest.is_empty(),
        });
        if rest.is_empty() {
            return frames;
        }
    }
}

/// `prints` a reconnect recovered, in frames.
pub(crate) fn recovered<'a>(
    symbol: &'a str,
    prints: &'a [Trade],
) -> impl Iterator<Item = PluginToHostMsg> + 'a {
    prints
        .chunks(PRINTS_PER_FRAME)
        .map(move |frame| PluginToHostMsg::RecoveredTrades {
            symbol: symbol.to_owned(),
            trades: trades(frame),
        })
}

/// A `notice` the user should act on. The kit's carries no next step and always
/// names a symbol.
pub(crate) fn attention(
    symbol: Option<&str>,
    headline: String,
    next_step: Option<&str>,
) -> PluginToHostMsg {
    PluginToHostMsg::Notice {
        level: PluginNoticeLevel::Attention,
        symbol: symbol.map(str::to_owned),
        headline: Some(headline),
        next_step: next_step.map(str::to_owned),
        unlisted: None,
    }
}
