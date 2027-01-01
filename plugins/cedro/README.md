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
- **Day tape journal**: every print is appended to `tapes/<yyyymmdd>/<SYMBOL>.tape` in the
  plugin's data folder, flushed at least once a second. On subscribe the day's file is merged
  with the `GQT` snapshot (deduplicated by trade id) and sent as the backfill; the stretch
  neither covers goes out as `tape_gap`. No recording is deleted.
  - `SAB` / `UAB` (`Z:`): positional aggregated L2 book (`book_snapshot` / `book_delta`, removing
    price levels with quantity `"0"`).
  - `GCH` (`H:`): historical candles (`1`, `3`, `5`, `15`, `30`, `D`, `1W`, `1M`, `1Y`) with
    request IDs capped at 14 characters (`E:14`).
  - `SQT` / `USQ` (`T:`): incremental per-symbol `BTreeMap` quote state (`quote_reference`).
  - `SWM`, `GTC`, `GUP PM`: system warnings, BRT (UTC-3) session date sync, and Real-Time vs Delay
    permission detection.

## Replay

`quantick-plugin-cedro replay` lets quantick's replay page download the recorded days of a
symbol. It reads the tapes and nothing else: no login and no network, also while the live plugin
records.

- A day is offered once its date (BRT) has passed.
- A print with no stated side takes it from the price move, as on the live chart, and the file
  says so.
- The stretches the tape knows it missed show as holes. A tape cannot prove it covers the whole
  session, so a day with none shows "holes not checked".
- The candles before a day come from earlier recorded days only, marked incomplete.
- A `CEDRO_TAPE_DIR` saved in Quantick's settings does not reach this command; one set as a
  variable does.

## Configuration

`plugin.toml` declares each value under `[[settings]]`, with the variable the program reads it
from. Quantick sets the variable for what was saved in it
([settings](../../docs/plugins/PROTOCOL.md#settings)); a variable you set yourself still works.
A value saved in Quantick wins over the variable, which wins over `config.toml`.

- `CEDRO_USER` (required)
- `CEDRO_PASSWORD` (required, secret)
- `CEDRO_SOFTWARE_KEY` (optional, secret)
- `CEDRO_HOSTS` (optional comma-separated override, e.g. `crystalhomologacao.cedrotech.com:81`)
- `CEDRO_CONNECT_TIMEOUT_MS`, `CEDRO_HANDSHAKE_TIMEOUT_MS`, `CEDRO_RECONNECT_DELAY_MS`: the
  `config.toml` keys of the same names
- `CEDRO_TAPE_DIR` (see below)

## Where it keeps things

quantick names the data folder in `QUANTICK_PLUGIN_DATA_DIR`:
`<quantick data folder>/plugin-data/cedro-crystal/`. Recordings are in `tapes/`, settings in
`config.toml`. The plugin folder holds code only and can be replaced.

At each start, what an earlier version left in the plugin folder (`tapes/`, `config.toml`) is
brought over: hard-linked, or copied where a link cannot be made. Nothing is deleted or
overwritten; a file that differs from the one in the data folder is kept as `<name>.1`,
`.2`... A file that cannot be moved is still read where it is, and the log says so.

**Updating from a version that recorded beside the executable:** copy the new program over the
old one, keep the folder, and start it once. Only then remove or replace the folder.

`CEDRO_TAPE_DIR` names the tapes folder instead, and then nothing is brought over. `--config`
wins over the data folder's `config.toml`, so a `config.toml` in the plugin folder, which
quantick passes that way, still wins while it is there. Without the variable (an older quantick) the
plugin records beside its executable.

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
