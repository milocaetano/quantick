# quantick-plugin-cedro

Standalone Quantick market data provider plugin for **Cedro Socket Crystal PRO** (B3),
implementing **Quantick Provider Plugin Protocol v1** over loopback NDJSON.

## Features

- **Single multiplexed TCP connection** (port `81`) with a dedicated async reader task draining
  lines into a bounded channel.
- **Anti-lockout protection**: stops auto-reconnecting immediately on `E:6`, `E:7`, `E:8`, or `E:9`
  and emits an `attention` notice to Quantick.
- **Host failover & `E:12` redirects**: automatically fails over across configured Cedro hosts,
  follows `E:12:<host>` redirects, and re-subscribes active symbols.
- **Clean shutdown**: sends `QUIT\r\n` before closing the TCP socket on `shutdown` or host EOF.
- **Full Crystal PRO parsers**:
  - `GQT` / `UQT` (`V:`): tape snapshot (`tape_backfill`) and live `trade` stream with aggressor
    normalization (`A` -> `buy`, `V` -> `sell`, others -> `unknown`). A print
    whose time cannot be read is skipped and counted in the log.
- **Day tape journal**: every print is appended to `tapes/<yyyymmdd>/<SYMBOL>.tape` beside the
  executable (`CEDRO_TAPE_DIR` overrides), flushed at least once a second. On subscribe the day's
  file is merged with the `GQT` snapshot (deduplicated by trade id) and sent as the backfill; the
  stretch neither covers goes out as `tape_gap`. The newest 5 session dates are kept.
  - `SAB` / `UAB` (`Z:`): positional aggregated L2 book (`book_snapshot` / `book_delta`, removing
    price levels with quantity `"0"`).
  - `GCH` (`H:`): historical candles (`1`, `3`, `5`, `15`, `30`, `D`, `1W`, `1M`, `1Y`) with
    request IDs capped at 14 characters (`E:14`).
  - `SQT` / `USQ` (`T:`): incremental per-symbol `BTreeMap` quote state (`quote_reference`).
  - `SWM`, `GTC`, `GUP PM`: system warnings, BRT (UTC-3) session date sync, and Real-Time vs Delay
    permission detection.

## Configuration

Credentials are read strictly from environment variables (never hardcoded):

- `CEDRO_USER` (required)
- `CEDRO_PASSWORD` (required)
- `CEDRO_SOFTWARE_KEY` (optional)
- `CEDRO_HOSTS` (optional comma-separated override, e.g. `crystalhomologacao.cedrotech.com:81`)

## Build & Verify

```powershell
cargo fmt --manifest-path plugins/cedro/Cargo.toml -- --check
cargo clippy --manifest-path plugins/cedro/Cargo.toml --all-targets -- -D warnings
cargo test --manifest-path plugins/cedro/Cargo.toml
```

## CLI Usage

```powershell
quantick-plugin-cedro --host 127.0.0.1 --port <PORT> --secret-file <PATH> [--config <PATH>]
```
