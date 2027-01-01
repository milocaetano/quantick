# MetaTrader 5 Provider Plugin (`metatrader5`)

Installable Quantick Provider Plugin speaking **Quantick Provider Plugin Protocol v1** (NDJSON over loopback TCP) to stream MetaTrader 5 market data into Quantick over a single multiplexed connection.

## Features

- **Multi-symbol single connection**: Subscribes to tape and Depth of Market for multiple symbols over one host connection.
- **Tape detection (`trades` vs `quotes`)**: Probes the terminal for executed trade ticks (`COPY_TICKS_TRADE`). Broker-quoted CFDs that never print trades automatically narrow `symbol_capabilities` (`traded_volume: false`, `deal_counter: false`) and emit synthetic mid-price ticks.
- **Depth of Market (`book_snapshot` / `book_delta`)**: Publishes limit levels only (excluding `BOOK_TYPE_*_MARKET` rows), rejects crossed pre-open auction books, and diffs successive DOM images into incremental updates.
- **OHLCV history (`fetch_ohlcv`)**: Walks backwards with `copy_rates_from` and adaptively halves page sizes when the terminal's *Max bars in chart* cap rejects a request (`-2`). Uses `real_volume` on exchange tapes and `tick_volume` on quote-only CFDs.
- **History paging (`load_older`)**: Expanding-window `copy_ticks_range` walk with millisecond-safe page boundaries, terminal floor verification, and isolated tick-rule context.
- **Session deal counter (`deal_counter`)**: Emits `SYMBOL_SESSION_DEALS` updates on live ticks for exchange tapes so `trades:N` bars remain accurate.
- **Server-to-UTC conversion**: Measures `server_utc_offset_s` from live ticks (snapped to the 15-minute timezone grid), caches it, and converts all emitted timestamps to UTC milliseconds.
- **Graceful degradation**: If the `MetaTrader5` Python package is missing or the terminal is closed, the plugin stays connected and emits a `notice` with `level="attention"` rather than crashing.

## Requirements

- Python 3.10+
- Running, logged-in MetaTrader 5 terminal (Windows)
- `pip install MetaTrader5` (for live terminal access; not required to run the test suite)

## Usage

Quantick launches the plugin using `plugin.toml`:

```bash
python quantick_plugin_mt5.py --host 127.0.0.1 --port <PORT> --secret-file <PATH> [--config <PATH>]
```

Optional flags:

- `--utc-offset-s <SECONDS>`: Explicit `server_time - UTC` offset (e.g. `-10800` for B3).
- `--side-mode tick_rule|flags`: Aggressor side inference mode (default: `tick_rule`).
- `--tick-poll-ms <MS>`: Tick polling interval (default: `20`).
- `--book-poll-ms <MS>`: DOM polling interval (default: `5`).
- `--clock-cache <PATH>`: JSON file used to persist measured UTC offsets.

## The bridges

[`bridge/`](bridge/README.md) holds the MetaTrader 5 expert advisor and the Python bridges quantick starts today; [`tools/`](tools) the session exporter and tick recorder. The provider plugin above them is a draft that does not ship: a package holds only these two folders, with no `plugin.toml`.

## Running Tests

The unit and loopback integration test suite uses a deterministic in-memory `FakeMt5Backend` and runs without MetaTrader 5 installed:

```bash
python -m unittest discover -s plugins/metatrader/tests -v
```
