# Quantick Provider Plugin Protocol v1

Quantick supports out-of-process market-data and execution provider plugins.
Each plugin runs as a child process supervised by `quantick-feed-plugin` and
communicates with Quantick over a loopback TCP socket using newline-delimited
JSON (NDJSON).

## Transport & Security

- **Transport**: TCP on `127.0.0.1` only (never bound to a public interface).
- **Framing**: UTF-8 NDJSON — one complete JSON object per line, terminated by
  `\n` (`0x0A`). Empty lines are ignored.
- **Authentication**: Quantick generates a per-run random secret and writes it
  to a private, owner-readable file whose path is passed via `--secret-file`.
  The plugin reads the secret and includes it in its initial `hello` frame.
  Connections with a missing or mismatched secret are closed immediately.
- **Data honesty**: Prices and quantities are exact decimal values (serialized
  as JSON strings or numbers parsable as `Decimal`). Timestamps are UTC epoch
  milliseconds (`i64`). Capabilities are declared explicitly; unsupported
  features must be reported as `false`, never synthesized.

## Command-Line Arguments

When Quantick launches a plugin from its manifest `command`, it appends the
following arguments:

| Argument | Required | Description |
| --- | --- | --- |
| `--host <addr>` | Yes | Loopback host address the Quantick host listens on (e.g. `127.0.0.1`). |
| `--port <u16>` | Yes | Ephemeral TCP port bound by the Quantick host for this plugin session. |
| `--secret-file <path>` | Yes | Path to the owner-only file containing the per-run authentication secret. |
| `--config <path>` | No | Optional path to the plugin-specific configuration file, when configured. |

## Manifest Schema (`plugin.toml`, v1)

Each installed plugin ships a `plugin.toml` manifest:

```toml
schema = 1
id = "example-venue"
name = "Example Venue"
short_name = "EXV"
chip = "E"
version = "0.1.0"
description = "Out-of-process market data plugin for Example Venue."
capabilities = ["market_data"]
command = ["quantick-plugin-example"]
single_connection = true
bridged = false
default_symbols = ["BTCUSDT"]
```

### Field Rules

- `schema`: Must equal `1`.
- `id`: Non-empty lowercase kebab-case identifier (`a-z`, `0-9`, `-`, starting
  and ending with an ASCII alphanumeric character, no consecutive `--`).
- `name`: Non-empty human-readable venue name.
- `short_name`: Non-empty short tag for chart tabs (e.g. `CED`, `MT5`).
- `chip`: Single non-whitespace, non-control character displayed in the venue chip.
- `version`: Non-empty version string (SemVer recommended).
- `description`: Optional concise plain-English description of the plugin (defaults to `""`).
- `capabilities`: Non-empty array of `"market_data"` and/or `"execution"`.
- `command`: Non-empty argv array (`command[0]` must be non-empty).
- `single_connection`: `true` if one plugin process multiplexes multiple
  symbols over a single TCP connection; `false` if one process runs per symbol.
- `bridged`: `true` if the plugin bridges a local desktop terminal or external
  application.
- `default_symbols`: Default symbols offered when adding a feed for this plugin
  (each entry non-empty, no leading or trailing whitespace).

## Message Framing

Every message carries a `"type"` discriminator in `snake_case`.

### Host → Plugin (`HostToPluginMsg`)

| `type` | Fields | Description |
| --- | --- | --- |
| `ping` | `seq: u64` | Liveness check; plugin must reply with `pong` carrying the same `seq`. |
| `subscribe_tape` | `symbol: String`, `backfill_count?: usize` | Start streaming trades for `symbol`, optionally backfilling up to `backfill_count` recent prints. |
| `unsubscribe_tape` | `symbol: String` | Stop streaming trades for `symbol`. |
| `subscribe_book` | `symbol: String`, `depth?: u32` | Start streaming synchronized L2 depth for `symbol`. |
| `unsubscribe_book` | `symbol: String` | Stop streaming L2 depth for `symbol`. |
| `fetch_ohlcv` | `request_id: u64`, `symbol: String`, `interval_ms: i64`, `span_ms: i64`, `before_ms?: i64` | Request venue-native candle history. Plugin answers with one or more `ohlcv_history` frames ending in `is_last: true`. |
| `load_older` | `request_id: u64`, `symbol: String`, `before_ms: i64`, `count: usize` | Request up to `count` trades strictly older than `before_ms`. Plugin answers with `history_prepended`. |
| `list_symbols` | `request_id: u64`, `query?: String` | Request available symbols matching optional `query`. Plugin answers with `symbols_list`. |
| `shutdown` | *(none)* | Request graceful shutdown before the host closes the socket. |

### Plugin → Host (`PluginToHostMsg`)

| `type` | Fields | Description |
| --- | --- | --- |
| `hello` | `protocol: u32`, `plugin_id: String`, `version: String`, `secret: String`, `data_mode?: PluginDataMode`, `capabilities?: PluginCapabilitiesWire` | First frame sent after connecting. `protocol` must equal `1`. |
| `pong` | `seq: u64` | Reply to `ping`. |
| `notice` | `level: PluginNoticeLevel`, `symbol?: String`, `headline?: String`, `next_step?: String`, `unlisted?: String` | Transport lifecycle or operator-facing status notice (`connected`, `working`, `reconnecting`, `attention`, `clear`). |
| `symbol_capabilities` | `symbol: String`, `data_mode?: PluginDataMode`, `capabilities: PluginCapabilitiesWire` | Narrowed capabilities for a specific `symbol` once known. |
| `tape_backfill` | `symbol: String`, `trades: PluginTradeWire[]`, `complete?: bool` | Initial backfill of historical trades for `symbol`, in timestamp order. A long one arrives as several frames, each under the host's 4 MiB line limit and never splitting a millisecond; `complete: true` marks the last. |
| `tape_gap` | `symbol: String`, `from_ms: i64`, `to_ms: i64` | Market time inside the backfill no recording covers, sent after the `tape_backfill` it qualifies. The host marks it on the chart as a gap of unknown loss. |
| `trade` | `symbol: String`, `trade: PluginTradeWire` | Single live trade print. |
| `trades_batch` | `symbol: String`, `trades: PluginTradeWire[]` | Ordered batch of live trade prints. |
| `book_snapshot` | `symbol: String`, `timestamp_ms: i64`, `sequence?: u64`, `bids: PluginBookLevelWire[]`, `asks: PluginBookLevelWire[]` | Complete L2 order-book image. `timestamp_ms` is on the clock of the symbol's trade prints, never a different one: a print and the book it traded against must share an axis. A venue whose book carries no time stamps it from its newest print carried forward (the Cedro plugin's `book_clock`). |
| `book_delta` | `symbol: String`, `timestamp_ms: i64`, `sequence?: u64`, `bids: PluginBookLevelWire[]`, `asks: PluginBookLevelWire[]` | Incremental L2 book update (`quantity == 0` removes a level). |
| `ohlcv_history` | `request_id: u64`, `symbol: String`, `interval_ms: i64`, `candles: PluginCandleWire[]`, `is_last?: bool` | Response slice to `fetch_ohlcv`. |
| `history_prepended` | `request_id: u64`, `symbol: String`, `trades: PluginTradeWire[]`, `exhausted?: bool` | Response to `load_older`. |
| `quote_reference` | `symbol: String`, `timestamp_ms?: i64`, `prev_close?: Decimal`, `open?: Decimal`, `high?: Decimal`, `low?: Decimal`, `last?: Decimal`, `tick_size?: Decimal`, `data_mode?: PluginDataMode` | Venue session reference prices (previous close, OHLC, last), optional tick size, and timeliness mode. |
| `deal_counter` | `symbol: String`, `timestamp_ms: i64`, `deals: u64` | Venue-reported running session deal counter. |
| `symbols_list` | `request_id: u64`, `symbols: PluginSymbolInfoWire[]` | Response to `list_symbols`. |

### Enumerations

- `PluginDataMode`: `"realtime"`, `"delay"`, `"eod"`, `"unknown"`.
- `PluginTradeSide`: `"buy"`, `"sell"`, `"unknown"`.
- `PluginNoticeLevel`: `"connected"`, `"working"`, `"reconnecting"`, `"attention"`, `"clear"`.
- `PluginCapabilitiesWire`: boolean flags `book_capture`, `history_paging`,
  `traded_volume`, `deal_counter`, `ohlcv_history`, `ohlcv_aggressor_split`,
  `native_candle_intervals`, `order_routing`.

`PluginTradeWire` carries `timestamp_ms`, `price`, `quantity`, `side?`,
`trade_id?` and `deal_count?: u64`, the exchange deals folded into the print.
Prints with a `deal_count` feed the host's own deal counter: one reading per
tape second (a batch delivers only its newest), counted from the first such print, so `trades` bars cut on deals
however the plugin folds them. A plugin sends either `deal_count` or
`deal_counter` messages for a symbol, never both.

### When a session ends

The host starts a plugin that ended again after 1, 2, 5, 15 and 30 s, then
stops and says so; a session of a minute gives the tries back. Only live
market data proves a login, so a plugin that never delivered any is not started
again, and two tries in a row without any are the last. The host first waits
for the old process to be gone, or kills it. The new session gets the same
subscriptions: a `tape_backfill` that reaches back to the last print closes the
hole, and one that does not leaves a marked gap. The charts keep their history.

A plugin whose login is refused sends an `attention` notice before it exits.
While that notice stands the host does not start it again; Reconnect and Reload
do, also when the plugin is still running. They also start a plugin again that
has sent no market data for two minutes, on every tab it serves. Both wait 10 s
after a start or such a notice, unless live market data came since, and the
chart says how long is left.
