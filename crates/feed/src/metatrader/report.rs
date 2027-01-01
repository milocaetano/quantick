//! What a session reports: its capabilities, its bind-failure notice and its status log lines.

use super::*;
use quantick_sources::config::split_host_port;

/// What a session that just said hello can really offer.
///
/// The facts the chart cannot observe for itself: whether this symbol has a
/// book and whether it has a tape. Both come from the bridge, and both are
/// per-symbol — the same terminal serves a B3 contract with real depth and real
/// prints, and a broker CFD with neither.
///
/// Candle history is not one of them. The hello's `rates` flag is a *hint* that
/// a block is coming, not a capability: nothing here can be fetched on demand,
/// so publishing it at hello would advertise data that does not exist yet, and
/// a consumer asking on the strength of it would cache the honest empty answer
/// and never see a reason to ask again. What is published instead is
/// `has_block` — whether a block is in hand *now* — which is false at every
/// hello except a reconnect that still holds the previous session's, and rises
/// when the block lands.
pub(super) fn session_capabilities(
    tape: TapeKind,
    book_levels: Option<u32>,
    has_block: bool,
    ohlcv_generation: u64,
    ohlcv_daily_generation: u64,
    history_paging: bool,
    deal_counter: bool,
) -> FeedCapabilities {
    FeedCapabilities {
        transport: true,
        book_capture: book_levels.is_some_and(|levels| levels > 0),
        // Whether *this session's* bridge answers a request for older ticks.
        // Not a property of MetaTrader and not one of the provider: the same
        // build talks to a bridge that pages and to one that does not, and
        // guessing from the provider name would offer the trader a button that
        // silently returns nothing.
        history_paging,
        history_boundary: None,
        traded_volume: tape == TapeKind::Trades,
        // Whether this session's bridge stamps its live ticks with the
        // venue's deal counter — the only count a deal bar can be cut from.
        // A fact about the session like `history_paging`, never the provider.
        deal_counter,
        ohlcv_history: has_block,
        // Carried across the hello rather than reset: a reconnect does not
        // un-deliver the blocks that came before it.
        ohlcv_generation,
        ohlcv_daily_generation,
        // A MetaTrader candle has one volume and no side: half each.
        ohlcv_aggressor_split: false,
        // The bridge pushes one block; it cannot be asked for an interval.
        native_candle_intervals: false,
        // A live terminal: the account it is logged into can take orders.
        order_routing: true,
    }
}

/// What to tell the user when this symbol's port could not be opened.
///
/// Three different things produce this, and only one of them is fixed in the
/// config file. The likeliest by far — now that tabs make opening the same
/// market twice a single click — is a second tab already charting this symbol,
/// which no `[metatrader.ports]` edit can help: one port carries one symbol,
/// so the map has nowhere left to put it. Prescribing the config edit for that
/// case would send someone to the wrong file, so all three are named and the
/// actionable one leads.
///
/// Which one it actually is cannot be decided from here — this feed knows only
/// that the bind failed, not what else the app has open. Naming the causes in
/// likelihood order is the honest version of that.
pub(super) fn bind_failure_notice(symbol: &str, error: &Mt5Error) -> FeedNotice {
    let addr = match error {
        Mt5Error::Bind { addr, .. } | Mt5Error::NotThisMachine { addr } => addr,
    };
    FeedNotice::attention(
        format!("quantick could not open the MetaTrader port for {symbol}"),
        format!(
            "Nothing can listen on {addr}. Most likely another tab in this window already \
             charts {symbol} — one port carries one symbol, so close it and this tab takes \
             over. Otherwise: another quantick instance is holding {addr}, or a different \
             symbol is mapped to that port under [metatrader.ports]. quantick keeps \
             retrying, so freeing the port is enough — the chart reconnects on its own."
        ),
    )
}

/// What to tell the user when `listen_addr` is not this machine's alone:
/// what is wrong, which setting, and what to write instead. The headline
/// carries all three, being what an empty chart shows without a click.
pub(super) fn not_local_notice(symbol: &str, listen_addr: &str) -> FeedNotice {
    let port = split_host_port(listen_addr).map_or(9100, |(_, port)| port);
    FeedNotice::attention(
        format!(
            "listen_addr \"{listen_addr}\" is not this machine alone: set listen_addr \
             under [metatrader] to \"127.0.0.1:{port}\" and restart quantick"
        ),
        format!(
            "quantick did not open the MetaTrader port for {symbol}. Prices come from a \
             bridge on this machine only, so run it here."
        ),
    )
}

/// Surface bridge-connection transitions in the app's log stream.
pub(super) fn log_status(symbol: &str, status: &Mt5Status) {
    match status {
        Mt5Status::Waiting { addr } => info!(
            target: "quantick::app",
            schema_version = 1_u8,
            event_code = "MT5_WAITING_FOR_BRIDGE",
            symbol,
            addr = %addr,
            "waiting for the QuantickBridge EA (see plugins/metatrader/bridge/README.md)"
        ),
        Mt5Status::Connected {
            symbol: hello_symbol,
            broker_symbol,
            tape,
            book_levels,
            rates,
            history_paging,
            deal_counter,
            ..
        } => info!(
            target: "quantick::app",
            schema_version = 1_u8,
            event_code = "MT5_BRIDGE_STREAMING",
            symbol,
            hello_symbol = %hello_symbol,
            broker_symbol = %broker_symbol,
            // The two facts that decide what the chart may offer — right where
            // "why is the volume-bar option greyed out?" gets answered.
            tape = ?tape,
            book_levels = book_levels.unwrap_or(0),
            rates,
            // And the one that decides whether "load older" does anything.
            history_paging,
            // And the one that decides whether `trades` bars are offered.
            deal_counter,
            "bridge connected and streaming"
        ),
        Mt5Status::Lost { reason } => warn!(
            target: "quantick::app",
            schema_version = 1_u8,
            event_code = "MT5_BRIDGE_LOST",
            symbol,
            reason = %reason,
            "bridge session ended; feed keeps listening"
        ),
    }
}
