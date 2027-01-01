# Quantick Provider Plugin Protocol v1

Quantick supports out-of-process market-data and execution provider plugins.
Each plugin runs as a child process supervised by `quantick-plugin-host` and
communicates with Quantick over a loopback TCP socket using newline-delimited
JSON (NDJSON).

**Start here** to add a broker: [the guide](../../.claude/skills/new-extension/references/broker.md).

This page is transport, manifest and market data. A plugin that sends orders also
reads [execution](EXECUTION.md) and [what it sees of the core](CORE.md).

## Transport & Security

- **Transport**: TCP on `127.0.0.1` only (never bound to a public interface).
- **Framing**: UTF-8 NDJSON — one complete JSON object per line, terminated by
  `\n` (`0x0A`). Empty lines are ignored.
- **Authentication**: Quantick generates a per-run random secret and writes it
  to a file whose path is passed via `--secret-file` (permissions below).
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
| `--secret-file <path>` | Yes | Path to the file containing the per-run authentication secret: owner-only on Unix; on Windows it has the folder's permissions. |
| `--config <path>` | No | Optional path to the plugin-specific configuration file, when configured. |

## Data Folder

A plugin folder holds code only: a new version replaces it. Quantick names the
folder for the plugin's own files in the `QUANTICK_PLUGIN_DATA_DIR` environment
variable: `<data folder>/plugin-data/<id>/`, made before the start and never
removed by Quantick. The secret file of a run is written there too. A plugin that ignores it keeps working; without it (an older
Quantick), use the plugin folder.

## Settings

A program plugin declares what its user sets, one `[[settings]]` entry each, and
Quantick keeps the values. The calls `plugin.settings.read` and
`plugin.settings.set` read and set them. No screen does yet, so until one does
nobody can set a plugin that declares a secret or sends orders.

| Key | Meaning |
| --- | --- |
| `key`, `label` | Required. The key (`a-z`, `0-9`, `_`) is never renamed. |
| `kind` | `text`, `secret`, `number` (whole), `switch`, `choice`, `list` (texts without commas), `time` (`HH:MM`). |
| `env` | Required: the variable the program reads it from; `A-Z`, `0-9`, `_`, not `QUANTICK_`. |
| `required`, `advanced` | How the form shows it. |
| `default` | What the plugin does with nothing set. Shown, never sent. Not for a secret. |
| `min`, `max`, `unit` | Of a number. |
| `choices` | Of a `choice`. |
| `secret_destination` | The value decides where secrets are sent. A secret is kept for the values these had when it was entered; with others it is not handed until entered again. |

At each start the plugin's process gets what was saved in its `env`, a list
joined by commas. A value saved in Quantick wins over the variable Quantick
inherited, which wins over the plugin's own config file; with nothing saved,
or an empty text or list, nothing is set.

Values are kept in `quantick-settings.toml` of the [data folder](#data-folder).
A file that does not read is moved aside, not deleted, and said; one a newer
Quantick wrote stays in place and nothing is saved over it. A value the manifest no longer takes is kept, said and not sent.

A secret is kept in the Windows Credential Manager, under a name that starts
`quantick/` and holds a hash of the data folder, the plugin's folder and the
`secret_destination` values (saved, else inherited; one written only in the
plugin's own config file is not seen). So it is asked again after the data or
plugin folder moves, for a plugin of the same id in another folder, and for
another destination; a new program copied over the same folder keeps it. A
plugin with a saved secret starts only a program that resolves, links followed,
inside its own folder: one found on `PATH` or outside it is not started. No
hash of the program is checked for market data.

The secret reaches the program as an environment variable and nothing else. In
the lines Quantick logs from the program's stderr, it blanks a secret written
verbatim, and one inherited under a secret's `env`; an escaped or encoded form
is not caught, nor one shorter than 4 bytes. A system without a credential
store keeps no secret. Quantick has no action that removes a plugin: delete its
`quantick/...` entries in the Credential Manager.

`plugin.settings.read` answers each setting with its source (saved, inherited,
default or unset) and value, and of a secret only whether a start gets one and
whether it is saved or inherited. An
inherited variable's value is never answered, and of a plugin that declares a
secret or sends orders only the trader's own hand is told values and sets
anything. Both calls go by the manifest the plugin was on with at launch.
`plugin.settings.set` changes several at once, `set`, `clear`, `secrets` and
`clear_secrets` naming each key once. A key or value the plugin does not take
changes nothing. Secrets are written first, then the values file in one write,
then cleared secrets are removed. A new destination's secrets are read by
nothing until the file is written; with the same destination, a secret stored
before a failure stays. A failure that saved something says `partly saved` and
is journaled by key; nothing is restarted after a failure, and a typed secret
counts as changed, so sending the change again applies it.

A market-data plugin is then stopped, and the tabs on it reconnect once its
stop is over (the process exited, or was killed; one that survives a kill may
still run), keeping their charts with the gap marked. A plugin that sends orders
is never restarted: what its first start of a run was handed is given to every
later one, market data included, until Quantick is started again. That stands
even when the credential store could not be read then; a plugin not yet started
in the run takes a change at its first start. A tab playing
a recording is left alone, and nothing is started for a plugin nothing uses.
`reenter_secrets` names those a new destination needs again; `clear_secrets`
removes the one of the destination in use, and of the one being left when the
same call changes it.

A program plugin first seen on a computer is not started until the user turns it
on in the Plugins panel; one [shipped with quantick](README.md#shipped-with-quantick)
is on until turned off.

The puzzle panel shows a gear beside a plugin that declares settings; it opens
the form in the drawer, where the trader types them. `plugin.settings.form` opens
or closes that form and says whose is open; nothing is typed or saved through it.
While the form has unsaved edits, an agent's call that would close it, open
another, or hide or turn the drawer is refused (`plugin_settings.form_in_use`).
A typed secret is held in one buffer, wiped when saved, cancelled or closed, and
between Save and the credential store it is copied in memory only.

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
asset_families = []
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
- `capabilities`: Non-empty array of `"market_data"` and/or `"execution"`, or
  `["scripts"]` alone: a folder of scripts, with no program. Every `.js` file
  beside `plugin.toml` is a script, listed as `<id>/<file>`, never written, and
  nothing in it counts or watches until asked to. This protocol does not apply
  to it.
- `command`: Non-empty argv array (`command[0]` must be non-empty); left out
  for `["scripts"]`.
- `single_connection`: `true` if one plugin process multiplexes multiple
  symbols over a single TCP connection; `false` if one process runs per symbol.
- `bridged`: `true` if the plugin bridges a local desktop terminal or external
  application.
- `default_symbols`: Default symbols offered when adding a feed for this plugin
  (each entry non-empty, no leading or trailing whitespace). With none, the
  feed starts empty until the trader adds a symbol.
- Optional facts (a Quantick that predates them ignores them):
  - `recovery_hint`: one sentence shown when the feed stops delivering.
  - `opening_look`: shipped bubble look its markets open on.
  - `history_page_size`: prints per page of a long history reach (default: the configured page).
  - `may_count_deals`: `false` if no session ever counts deals (default `true`).
  - `[starting_capabilities]`: the `hello` capability flags to hold before `hello` (default all `false`).
  - `[[feeds]]`: `id`, `name`, `symbols`, one per feed offered (default: one feed with the plugin's `id` and `default_symbols`).
    The plugin answers for each `id` as for its own: it takes the place of a built-in provider of that name (today `metatrader` only), and one process serves them all.
    Optional per feed: `short_name`, the chart tab's tag; `symbol_suffix` (`".p"`), the ending all its symbols carry after upper-case letters and digits, and that the plugin's other feeds refuse.
    A command names only the symbol, so feeds of one plugin that differ in market need the suffix.
- `asset_families`: Optional families of dated contracts that are one market,
  as `"PREFIX*"` (defaults to `[]`, each symbol its own market). Symbols of one
  family share drawings and one daily loss limit; an execution plugin may trade
  another contract for a chart's symbol only when both are one market. A
  `[[feeds]]` entry for the plugin that declares its own families wins; one
  with none, or an empty list, takes these. Entries follow the rule of
  `default_symbols`. A Quantick that predates the key ignores it.
  When a plugin first declares a family, drawings saved under a symbol such as
  `WINFUT` or `WINZ26` stay in the settings file unchanged, but charts of that
  market now show the family's drawings (`WIN*`), so the old ones are no longer
  visible. Alarms set on those old drawings cannot ring, because no chart shows
  the drawing they watch; alarms set on a fixed price keep working. The
  market's last-price progress and drawing autosave settings, and the trading
  lock's count of the day, also start afresh under the family. A lock section
  written for the old symbol does not apply to the family until it is moved,
  for example to `[assets."WIN*"]`; a notice and `trade.lock.read`
  (`moved_sections`) name it. A day locked on the old symbol, by the trader or
  a rule, holds entries on the family too, until the next date. Both need a
  feed of the family that still lists the old symbol.

  A family must hold one market only: `W*` would join `WIN` and `WDO`, their
  drawings and their loss limit. One without `*`, or only `*`, joins nothing;
  the launch notice says so and the plugin still loads.

## Days to replay

A plugin that can download days declares it:

```toml
[replay]
command = ["quantick-plugin-example", "replay"]
```

quantick runs it once per question, with `--symbol`, `--out` and `--probe` (which days) or `--day` and `--context-sessions`. The program is one of the plugin's own folder, started as the live one is: the plugin turned on, its declared `binary_sha256` checked, its data folder in the environment, no secret and no setting. Cancel kills it. `--out` is the plugin's own folder of the replay folder; write each day as `<out>/<SYMBOL>/<YYYY-MM-DD>.csv`.

It answers on stderr, one JSON object a line, as [`replay.rs`](../../crates/plugin-protocol/src/replay.rs) defines: `days`, `progress`, `context`, `done`, `failed`. `done.tape` is a file under `--out`, or the download fails. A day may give `bytes`, and `progress` `bytes` and `total_bytes`: the page then shows megabytes. Long lists and texts are cut.

## Message Framing

Every message carries a `"type"` discriminator in `snake_case`.

On a market-data session the host drops a line it cannot read (also one over the
4 MiB limit) and marks what may be missing; 100 in a row end it, and so does
90 s with no readable line: a plugin must not leave `ping` unanswered that long.

### Host → Plugin (`HostToPluginMsg`)

| `type` | Fields | Description |
| --- | --- | --- |
| `ping` | `seq: u64` | Liveness check; plugin must reply with `pong` carrying the same `seq`, in order: after every frame it sent for earlier commands, before any for later ones. The host drops the tape of a symbol it subscribed again until that `pong`. |
| `subscribe_tape` | `symbol: String`, `backfill_count?: usize` | Start streaming trades for `symbol`, optionally backfilling up to `backfill_count` recent prints. |
| `unsubscribe_tape` | `symbol: String` | Stop streaming trades for `symbol`. |
| `subscribe_book` | `symbol: String`, `depth?: u32` | Start streaming synchronized L2 depth for `symbol`. |
| `unsubscribe_book` | `symbol: String` | Stop streaming L2 depth for `symbol`. |
| `fetch_ohlcv` | `request_id: u64`, `symbol: String`, `interval_ms: i64`, `span_ms: i64`, `before_ms?: i64` | Request venue-native candle history, also for a symbol with no tape subscribed (quantick's daily exchange rates). Plugin answers with one or more `ohlcv_history` frames ending in `is_last: true`. |
| `load_older` | `request_id: u64`, `symbol: String`, `before_ms: i64`, `count: usize` | Request up to `count` trades strictly older than `before_ms`. Plugin answers with `history_prepended`. |
| `list_symbols` | `request_id: u64`, `query?: String` | Request available symbols matching optional `query`. Plugin answers with `symbols_list`. |
| `shutdown` | *(none)* | Request graceful shutdown before the host closes the socket. |

### Plugin → Host (`PluginToHostMsg`)

| `type` | Fields | Description |
| --- | --- | --- |
| `hello` | `protocol: u32`, `plugin_id: String`, `version: String`, `secret: String`, `data_mode?: PluginDataMode`, `capabilities?: PluginCapabilitiesWire`, `execution?` | First frame sent after connecting. `protocol` must equal `1`. `execution` is described under [Execution extension](EXECUTION.md#execution-extension). |
| `pong` | `seq: u64` | Reply to `ping`. |
| `notice` | `level: PluginNoticeLevel`, `symbol?: String`, `headline?: String`, `next_step?: String`, `unlisted?: String` | Transport lifecycle or operator-facing status notice (`connected`, `working`, `reconnecting`, `attention`, `clear`). |
| `symbol_capabilities` | `symbol: String`, `data_mode?: PluginDataMode`, `capabilities: PluginCapabilitiesWire` | Narrowed capabilities for a specific `symbol` once known. |
| `tape_backfill` | `symbol: String`, `trades: PluginTradeWire[]`, `complete?: bool` | Initial backfill of historical trades for `symbol`, in timestamp order. A long one arrives as several frames, each under the host's 4 MiB line limit and never splitting a millisecond; `complete: true` marks the last. |
| `tape_gap` | `symbol: String`, `from_ms: i64`, `to_ms: i64`, `missing_messages?: u64`, `non_monotonic?: bool` | Market time no recording covers, sent after the `tape_backfill` it qualifies or, after a reconnect, before the first print past the hole. The host marks it on the chart as a gap, of unknown loss without `missing_messages`. With `non_monotonic` it counts a repeated or backwards source id instead, and `from_ms`/`to_ms` are not read. |
| `trade` | `symbol: String`, `trade: PluginTradeWire` | Single live trade print. |
| `trades_batch` | `symbol: String`, `trades: PluginTradeWire[]` | Ordered batch of live trade prints. |
| `recovered_trades` | `symbol: String`, `trades: PluginTradeWire[]` | Prints made while the plugin was not hearing the venue, recovered after: oldest first, newer than every print sent, older than every print still to come. History: they build bars and move the paper mark; they fill no order, fire no strategy, ring no alarm. |
| `book_snapshot` | `symbol: String`, `timestamp_ms: i64`, `sequence?: u64`, `bids: PluginBookLevelWire[]`, `asks: PluginBookLevelWire[]`, `coverage?` | Complete L2 order-book image. `timestamp_ms` is on the clock of the symbol's trade prints, never a different one: a print and the book it traded against must share an axis. A venue whose book carries no time stamps it from its newest print carried forward (the Cedro plugin's `book_clock`). `coverage` says how much of the book this is: `{"limited": n}` at most `n` levels a side, `{"window": n}` a ladder of `n` that slides with the price; absent, the whole book. |
| `book_delta` | `symbol: String`, `timestamp_ms: i64`, `sequence?: u64`, `bids: PluginBookLevelWire[]`, `asks: PluginBookLevelWire[]` | Incremental L2 book update (`quantity == 0` removes a level). |
| `book_down` | `symbol: String`, `resyncing?: bool` | The venue's book is lost: the chart stops treating it as live until the next `book_snapshot`. `resyncing` when the venue still answers. |
| `ohlcv_history` | `request_id: u64`, `symbol: String`, `interval_ms: i64`, `candles: PluginCandleWire[]`, `is_last?: bool`, `incomplete?: bool` | Response slice to `fetch_ohlcv`. Set `incomplete` on the last frame when part of the span could not be read. |
| `history_prepended` | `request_id: u64`, `symbol: String`, `trades: PluginTradeWire[]`, `exhausted?: bool`, `by_trade_id?: bool` | Response to `load_older`, in timestamp order. The host drops trades at or after `before_ms` (after it, with `by_trade_id`) and refuses a page out of order. `exhausted` is not read: see `history_retention_reached`. |
| `quote_reference` | `symbol: String`, `timestamp_ms?: i64`, `prev_close?: Decimal`, `open?: Decimal`, `high?: Decimal`, `low?: Decimal`, `last?: Decimal`, `tick_size?: Decimal`, `data_mode?: PluginDataMode`, `day_open?: Decimal`, `valid_from_ms?: i64`, `valid_until_ms?: i64` | Venue session reference prices (previous close, OHLC, last), optional tick size, and timeliness mode. `day_open` is the open of the UTC day holding `timestamp_ms`, for a venue that measures its day from it; it wins over `prev_close`, and `open` is not read for this. `prev_close` holds for the UTC day holding `timestamp_ms`; a broker whose trading day is not that day states the span: `valid_from_ms` is the first millisecond it holds for (inclusive), `valid_until_ms` the first it no longer holds for (exclusive). One alone moves only its end, the other stays the UTC day's. A span that does not end after it starts is ignored, as if neither were sent. Neither applies to `day_open`. A later reference for the symbol replaces the former where their spans overlap; where they do not, a tab already open keeps both (the latest two), and a tab that joins is told only the later one. A plugin that declared `stops: "limit"` has to say the tick size of the watched symbol: without it the core cannot work out a `stop_limit` and sends no stop. Until the first live print, a `last` that differs from the newest print and is stated 5 s or more after it hides that print's price on the tab. |
| `deal_counter` | `symbol: String`, `timestamp_ms: i64`, `deals: u64` | Venue-reported running session deal counter. |
| `symbols_list` | `request_id: u64`, `symbols: PluginSymbolInfoWire[]`, `error?: String` | Response to `list_symbols`. `error` when the venue's list could not be read: an empty `symbols` alone means nothing matches. |

### Enumerations

- `PluginDataMode`: `"realtime"`, `"delay"`, `"eod"`, `"unknown"`.
- `PluginTradeSide`: `"buy"`, `"sell"`, `"unknown"`.
- `PluginNoticeLevel`: `"connected"`, `"working"`, `"reconnecting"`, `"attention"`, `"clear"`.
- `PluginCapabilitiesWire`: boolean flags `book_capture`, `history_paging`,
  `traded_volume`, `deal_counter`, `ohlcv_history`, `ohlcv_aggressor_split`,
  `native_candle_intervals`, `order_routing`, `history_retention_reached`: the
  venue keeps nothing older than the chart holds, so *load older* is withdrawn
  and the chart says why. Send it in `symbol_capabilities`, before the page that
  reached the limit, and state the symbol's capabilities on every
  `subscribe_tape`.

`PluginTradeWire` carries `timestamp_ms`, `price`, `quantity`, `side?`,
`trade_id?` and `deal_count?: u64`, the exchange deals folded into the print.
Prints with a `deal_count` feed the host's own deal counter: one reading per
tape second (a batch delivers only its newest), counted from the first such print, so `trades` bars cut on deals
however the plugin folds them. A plugin sends either `deal_count` or
`deal_counter` messages for a symbol, never both.

## Keeping the chart right

The plugin holds the venue's connection, so these are its job:

- **Reconnect.** The host is not told where the chart ends and needs no resume:
  it drops the overlap itself after the trader reconnects, and marks a hole older
  than the new backfill (no field asks to refill it). When the plugin
  reconnects on its own, send `notice` `reconnecting`, then `connected`, never
  send a print twice, and send a `tape_gap` for what it could not recover.
  `tape_backfill` is the opening history only: every frame of it goes before the
  symbol's first print, none follows, and `connected` is said after the last one
  (again, if it was said before). Prints recovered later, even before the first
  live one, go in `recovered_trades`, oldest first and ahead of the prints after
  them; prints made while the recovery runs and heard live stay `trade` or
  `trades_batch`. A recovered print sent in `trades_batch` counts as live: it
  fills orders and rings alarms. A Quantick that predates `recovered_trades`
  drops the line and says to update, without marking a gap.
- **Trade ids.** The host numbers prints itself. Drop repeats and find missing
  ids in the plugin, and report them with `tape_gap`.
- **Older pages.** To keep trades that share a millisecond, remember the venue id
  of the oldest print of each backfill and page sent. When `before_ms` is the
  time of one, page from that id and set `by_trade_id`; else answer with prints
  strictly older and leave it out. Leave it out too when tabs left two ids for
  one time.
- **Opening size.** `backfill_count` is what the host asks for, not a limit: a
  venue may open on more.
- **One candle request at a time.** Queue the next; do not answer it empty.
  Slices go newest first, each strictly older than the one before.
- **Settings.** The plugin inherits quantick's environment: a venue that takes a
  book depth reads `QUANTICK_BOOK_DEPTH` (`subscribe_book.depth` is not sent).
