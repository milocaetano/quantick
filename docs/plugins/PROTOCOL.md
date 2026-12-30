# Quantick Provider Plugin Protocol v1

Quantick supports out-of-process market-data and execution provider plugins.
Each plugin runs as a child process supervised by `quantick-feed-plugin` and
communicates with Quantick over a loopback TCP socket using newline-delimited
JSON (NDJSON).

**Start here** to add a broker: [the guide](../../.claude/skills/new-extension/references/broker.md).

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

## Message Framing

Every message carries a `"type"` discriminator in `snake_case`.

### Host → Plugin (`HostToPluginMsg`)

| `type` | Fields | Description |
| --- | --- | --- |
| `ping` | `seq: u64` | Liveness check; plugin must reply with `pong` carrying the same `seq`, in order: after every frame it sent for earlier commands, before any for later ones. The host drops the tape of a symbol it subscribed again until that `pong`. |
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
| `hello` | `protocol: u32`, `plugin_id: String`, `version: String`, `secret: String`, `data_mode?: PluginDataMode`, `capabilities?: PluginCapabilitiesWire`, `execution?` | First frame sent after connecting. `protocol` must equal `1`. `execution` is described under [Execution extension](#execution-extension). |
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
| `history_prepended` | `request_id: u64`, `symbol: String`, `trades: PluginTradeWire[]`, `exhausted?: bool` | Response to `load_older`, in timestamp order. The host drops trades at or after `before_ms` and refuses a page out of order. |
| `quote_reference` | `symbol: String`, `timestamp_ms?: i64`, `prev_close?: Decimal`, `open?: Decimal`, `high?: Decimal`, `low?: Decimal`, `last?: Decimal`, `tick_size?: Decimal`, `data_mode?: PluginDataMode` | Venue session reference prices (previous close, OHLC, last), optional tick size, and timeliness mode. A plugin that declared `stops: "limit"` has to say the tick size of the watched symbol: without it the core cannot work out a `stop_limit` and sends no stop. Until the first live print, a `last` that differs from the newest print and is stated 5 s or more after it hides that print's price on the tab. |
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

## Execution extension

The protocol version stays `1`. In this section, the core is the Quantick host.
`hello` gains an optional `execution` object:

| Field | Type |
| --- | --- |
| `version` | `1` |
| `venue` | `String` |
| `stops` | `"market"` or `"limit"` |
| `linked_exits` | `bool` |
| `flatten_cancels` | `"own"` or `"all"` |

- `hello.execution` alone turns execution on, and the core also requires
  `"execution"` in the manifest's `capabilities`. Without either, the plugin never
  receives or sends an execution message. `order_routing` keeps its market-data
  meaning and grants nothing here.
- An `execution` the core cannot read refuses the whole `hello`. The core also
  refuses a session whose `execution.version` it does not support. `null` is the
  same as no `execution`.
- `stops` says what a triggered stop becomes at the venue: a market or a limit order.
- `flatten_cancels: "all"` says a flatten also cancels orders the core did not send.
- In the messages this section adds, a `Decimal` is a JSON string, never a number:
  a number may pass through a float. It has no sign but `-`, no separator, no
  leading zero, and a digit on each side of a point. 28 significant digits with 28
  decimal places always fit; a longer one may be refused, and is never rounded. A
  plugin rounds an average price to fit. The older `quote_reference`
  accepts both; an execution plugin sends strings, and an execution session holds
  its `last` to this rule. A market-data session still accepts a number and rounds
  a longer string.
- Every price and quantity the core sends is above zero, and so is the `last` of an
  execution session. A `symbol` or `id` is not blank and has no white space around it.
- A reader drops a line it refuses, logs it and goes on. It answers when the line
  names an `id` or a `request`. A core asks for a snapshot, so that a lost fill is
  seen; if it refuses that one too, it tells the trader.

An execution session is started by the core's connector with the usual arguments
and secret. A session is one connection. `request` numbers increase across sessions
and are never used again: a core starts above both the time in milliseconds and the
last number it stored, if it stores one. The plugin sends `exec_link` after
its `hello`, and again when the link changes.

### Core → Plugin

| `type` | Fields | Description |
| --- | --- | --- |
| `exec_watch` | `symbol: String` | Execution symbol to report on. |
| `order_place` | `account: AccountName`, `id: String`, `symbol: String`, `side: OrderSide`, `kind: OrderKind`, `role: OrderRole`, `quantity: Decimal`, `price?: Decimal`, `stop_price?: Decimal`, `stop_limit?: Decimal` | Create one order. `role` is `"entry"` or `"close"` only. `kind` decides the prices, and no other is sent: `"market"` none; `"limit"` `price`; `"stop"` `stop_price`, plus `stop_limit` when the plugin declared `stops: "limit"`. |
| `protect_place` | `account: AccountName`, `stop_id?: String`, `target_id?: String`, `symbol: String`, `side: OrderSide`, `quantity: Decimal`, `stop_price?: Decimal`, `stop_limit?: Decimal`, `target_price?: Decimal` | The protective set of `symbol`; at most one exists at a time. `stop_id` comes with `stop_price`, plus `stop_limit` when the plugin declared `stops: "limit"`; `target_id` comes with `target_price`. With both ids the two orders are linked: one fills, the other is cancelled by the venue. A part that fills cancels nothing: the other order stays, or is reported with a smaller `quantity`. A plugin with `linked_exits: false` refuses the two-id form. |
| `order_amend` | `account: AccountName`, `request: u64`, `id: String`, `price?: Decimal`, `stop_price?: Decimal`, `stop_limit?: Decimal` | Change the prices of a working order, never its quantity. An omitted price stays as it is, and at least one is present: a plugin answers an amend without a price with `ok: false`. `stop_limit` is refused at a plugin that declared `stops: "market"`. A new size is a cancel, its confirmation, then a new order. |
| `order_cancel` | `account: AccountName`, `request: u64`, `id: String` | Cancel an order. |
| `flatten` | `account: AccountName`, `request: u64`, `symbol: String` | Close the account's whole net position on `symbol`, by rules 11, 12 and 14. |
| `exec_snapshot_request` | `request: u64`, `symbol: String` | Ask for an `exec_snapshot`. |

### Plugin → Core

| `type` | Fields | Description |
| --- | --- | --- |
| `exec_account` | `login: u64`, `server: String`, `company: String`, `trade_mode: TradeMode`, `margin_mode: MarginMode`, `balance?: Decimal`, `currency: String` | The broker account. `server` is not blank and has no white space around it; the core refuses an `exec_account` that breaks this. Sent after `hello`, and again when `login`, `server` or `trade_mode` changes, by rule 15. |
| `exec_link` | `up: bool`, `sentence?: String` | The plugin's link to the broker. |
| `exec_status` | `entries: "allowed" \| "blocked"`, `sentence?: String` | Whether the plugin takes new entries. |
| `order_report` | `id?: String`, `own: bool`, `venue_ref?: String`, `symbol: String`, `side: OrderSide`, `kind: OrderKind`, `role?: OrderRole`, `status: OrderStatus`, `quantity: Decimal`, `filled: Decimal`, `avg_price?: Decimal`, `price?: Decimal`, `stop_price?: Decimal`, `triggered?: bool`, `reason?: RefusalReason`, `text?: String` | State of one order. `filled` is cumulative; with `status: "unknown"` it is what the plugin has seen, not a final amount. `price` is the limit price, of a limit order or of a stop that has one. `triggered: true` says that a stop became a limit order and rests: a plugin with `stops: "limit"` reports it as soon as it sees that. The orders of a `protect_place` have the role `"stop"` and `"target"`. `own: true` requires an `id`. The closing orders of a flatten are reported `own: false`, `role: "close"`, with the `id` of rule 12; no other foreign order has that role. |
| `position_report` | `symbol: String`, `net?: Decimal`, `avg_price?: Decimal`, `inferred: bool` | Net position on `symbol`, negative when short. It includes every fill reported before it. A plugin that cannot assure that, or has no link to the broker, says `inferred: true`. Without `net` (absent or null) the position is unknown, never zero; that needs `inferred: true` and no `avg_price`. |
| `request_result` | `request: u64`, `ok: bool`, `reason?: RefusalReason`, `text?: String` | Result of the `order_amend` or `order_cancel` that carried `request`. |
| `flatten_result` | `request: u64`, `sent: bool`, `orders: order_report[]`, `reason?: RefusalReason`, `text?: String` | Answer to `flatten`, by rules 12 and 14. |
| `exec_snapshot` | `request: u64`, `symbol: String`, `orders: order_report[]`, `position: position_report`, `complete: bool` | Response to `exec_snapshot_request`. Nested objects carry no `type`. `complete: false` says an order or the position may be missing; a plugin without its link to the broker always says so. An absent `net` alone does not make it `false`. The core refuses a snapshot whose `position` names another symbol. `orders` lists, on the account last named, every order on the symbol not known to be final, own or foreign and of any day, `"unknown"` included, and every final order of the trading day the plugin received from the core or sent for a flatten. After a plugin restart, an order it never sent to the broker may be missing. |
| `quote_reference` | as above | The existing message, carrying the watched symbol's last price. |

### Execution Enumerations

- `AccountName`: the object `{ login: u64, server: String, trade_mode: TradeMode }`, all
  three as `exec_account` named them. A login alone names no account: two brokers, or a
  simulator and the real one, may share it. A `trade_mode` of `"unknown"` is a value
  like the others and does not make the account unknown.
- `OrderSide`: `"buy"`, `"sell"`.
- `OrderKind`: `"market"`, `"limit"`, `"stop"`.
- `OrderRole`: `"entry"`, `"close"`, `"stop"`, `"target"`.
- `OrderStatus`: `"queued"`, `"working"`, `"partially_filled"`, `"filled"`,
  `"cancelled"`, `"rejected"`, `"expired"`, `"unknown"`.
- `TradeMode`: `"demo"`, `"contest"`, `"real"`, `"unknown"`.
- `MarginMode`: `"netting"`, `"exchange"`, `"hedging"`, `"unknown"`.
- `RefusalReason`: `"account_mismatch"`, by rule 13. A reader takes any other value as a
  refusal without a known reason.

### Rules a Plugin Must Keep

1. An `id` is sent to the broker at most once. For a repeated `id` the plugin sends
   nothing to the broker and reports that order's current state again, or
   `status: "unknown"` if it does not know it. This check comes before every other
   rule, 8 and 9 included: a repeat is reported `"rejected"` only when that is
   already the order's known final state, because the first send may be live at the
   broker. A `protect_place` that repeats either id is a repeat as a whole, and
   nothing of it is sent. If its other id is new, that one is reported
   `"rejected"` with a `text` when the plugin knows it never sent it, and
   `"unknown"` when it cannot know, as when the repeated id was sent before a
   plugin restart.
2. The broker-side id is derived from `id` and back without stored state, so
   reports name `id` after a plugin restart.
3. `order_cancel` and `flatten` are never queued behind `order_place`.
4. While `entries` is `blocked`, `order_cancel`, `flatten`, `order_amend`,
   `protect_place` and a `role: "close"` order are still carried out.
5. On `shutdown` or end of file from the core: send nothing more to the broker,
   cancel nothing, exit.
6. Orders it did not receive from the core are reported with `own: false` and
   never touched. A `flatten` alone may cancel them: the closing orders of earlier
   flattens, and every order at a plugin that declared `flatten_cancels: "all"`.
7. Unknown is said, never guessed: `status: "unknown"`, `inferred: true`, no `net`.
8. A refused `order_place` or `protect_place` is answered with an `order_report`
   of `status: "rejected"` and a `text`, one for each `id` it carried. They carry
   no `request`, so no `request_result` follows.
9. A `protect_place` with new ids is refused while an order of the symbol's earlier
   set is known to be live. `"unknown"` does not refuse it: the core decides that.
10. An `order_cancel` of an order the plugin has queued and not sent drops it and is
    answered `ok: true`. A dropped order is reported `"cancelled"`, `filled: "0"`. A
    `role: "close"` order and a `flatten` are never queued: what does not reach the
    broker within 6 s of its arrival is refused and never sent.

### Flatten: What a Plugin Does

11. Each new `flatten` request is carried out once, whatever else is running. The
    same `request` again sends nothing and repeats the answer, if there is one. The
    plugin drops its queued orders of the symbol and cancels those rule 6 lets it.
    Once the cancels are answered, or after 2 s, it closes what is then open, never
    more than the position the broker shows, or the last one it stated since the
    plugin started, in both cases corrected by the fills the plugin has seen that
    this does not include. One venue call for all of this is fine. A flatten that
    arrives before an earlier one of the symbol has sent its closing orders replaces
    it: the earlier one sends none and answers `sent: false`. The 2 s still count
    from the arrival of the first flatten replaced this way. If `net` is unknown when
    it would close, "Position Without `net`" applies.

    What an earlier close still on its way may take is left out of the new one: the
    unfilled rest of every close that would reduce the position, is not final and was
    sent less than 12 s before, counted from the plugin's start when it does not know.
    The answer is then `sent: false` and lists that close: with its own status when the
    broker shows it, as `"unknown"` when its end is not known. After 12 s nothing is left
    out for it any more. The plugin never sends anything again by itself: a new request
    closes the rest. One venue call for the whole position cannot leave a part out. It
    is not made within 12 s of an earlier close or such a call that has not ended, and
    the answer is `sent: false`, unless the venue itself cancels or counts that one.
12. The closing orders of a flatten have the ids `flatten-<request>`,
    `flatten-<request>-2` and so on, by rule 2; no `id` of the core starts that way.
    Within 6 s of the flatten's arrival an unanswered one, or an unanswered venue
    call, is reported `"unknown"` under its id, and `flatten_result` is sent.
    `sent: false` says that part of the position may have got no close; with nothing
    to close it is `true` only when the broker itself shows that. `orders` lists
    every order of the symbol still working or `"unknown"`, foreign ones included.
    Only a position report says that the position is flat.

### Account: What a Plugin Does

13. Every message that can send something names its `account`. The plugin compares
    `login`, `server` and `trade_mode` with the broker's own right before each send, a
    queued order's included. If one differs, or the account is not known at that moment,
    it sends nothing and refuses with `reason: "account_mismatch"`: `status: "rejected"`
    for each `id`, or `ok: false`. That is final: nothing was sent. When one order of a
    protective set was already sent, that one is `"unknown"` instead. Rule 1 still comes
    first.
14. A `flatten` compares on arrival, and before each cancel and each close. Refused on
    arrival, it drops nothing and replaces no other. On a mismatch it sends nothing more
    and answers `sent: false` with that `reason`, unless it sent a close and has none
    left to send, when rule 12 applies. `orders` then lists the orders whose cancel it
    sent and saw confirmed, as `"cancelled"`, and every other order of the symbol on the
    named account not known to be final, as `"unknown"`.
15. Another `login`, `server` or `trade_mode` is another account; one not known is not,
    and no `exec_account` is sent until it is known. On another account the plugin
    refuses its queued orders and stops its flattens, by rules 13 and 14, and reports
    every order not known to be final as `"unknown"`. Then it sends the new
    `exec_account`, and after that nothing of the old account but the answer to an
    amend, a cancel, a flatten or an `id`. Nothing read from the new account is sent
    before: a plugin that polls checks the account after reading and before reporting.
    It forgets the position: what the broker stated before the change no longer counts.
    Back on an account it left, the plugin counts the orders of that account again.

### Position Without `net`

- A plugin leaves `net` out when it cannot work it out from a position it knew plus
  the fills it does not include: the broker has not stated one since the plugin
  started; the sign is not known; an order was changed outside the plugin after a
  fill and the broker does not show the position; or a known fill may or may not be
  included. This holds on a simulator too, and a plugin never adds up the day's
  orders instead.
- After the plugin's link to its broker was down, the last stated position no longer
  counts. `net` is left out until the broker states the position again, or until a
  complete list of the orders after the reconnect shows every fill the plugin missed.
- `net` is sent as soon as it is known. Only a report with `net` ends this, never
  fills alone. A position that only lacks known fills is corrected and sent with
  `inferred: true`, as in rule 11.
- Unless one broker call closes the whole position, which is still used by rule 11 and
  answered by rule 12, a flatten then cancels, closes nothing and is answered
  `sent: false`.
  Its `text` says so, and that a stop was cancelled too.
- Meanwhile the core sends no entry, close, reverse or protective set on that account
  and symbol. Protective orders already there stay, and a cancel, a flatten and the
  kill switch still go.
- After a position line it refuses, the core treats the position as unknown until it
  reads another: never as the old number, never as zero. If the line's symbol cannot
  be read, that goes for every symbol of the session.

### What the Core Does

- It sends each `id` once and never again, and treats an unanswered `id` or flatten
  as `"unknown"`. That blocks entries on its account and symbol until a report or
  snapshot shows it with another status, or the trader acknowledges it. Absence
  never settles it, at any venue. An `id` counts as unanswered 6 s after it was
  sent, and at once when its session ends. Before that it is on its way and blocks
  no other entry. A flatten does: entries on its account and symbol wait from its send
  until a position not `inferred` was read after it.
- After a line it cannot read, but for a `quote_reference`, it sends no entry until it
  has read a new snapshot. If that line may have been an `exec_account`, `exec_link` or
  `exec_status`, the plugin has to say it again first.
- It never trusts `exec_status` to block an exit.
- A message names the account it was decided on, never a newer one. When `exec_account`
  names another, a waiting exit is dropped, and the trader is told.
- What follows an `exec_account` belongs to that account, an `exec_snapshot` always
  included. The exception is the answer to an amend, a cancel, a flatten or an `id` sent
  for an earlier one.
- After an `exec_account` it refuses, the core knows no account until it reads another:
  it sends nothing that names one, credits nothing but the answers just named, and tells
  the trader.
- It never sends a stop and a target as two sets, nor a new set before each order of
  the earlier one is final or acknowledged.

### Exits: What the Core Does

- Close orders, flattens and the exit half of a reverse are exits, sent one at a
  time per account and symbol. The next waits until each earlier one was answered, its
  orders are final and a position not `inferred` was read after that. From 6 s after
  the latest earlier one was sent it goes anyway, with the notice "an earlier close
  may still execute", never a question.
- One exit waits at a time. A flatten takes the place of one that is not a flatten;
  any other press changes nothing, and the trader reads "an exit is already on its
  way". The kill switch never waits, and drops the exit that does. A reverse
  pressed while an earlier exit is not finished always loses its entry half, and the
  trader is told.
- The kill switch flattens the contract shown at once, and asks for a snapshot of
  every other contract of the symbol map. One with a position or an own order gets one
  flatten, at once if the core knew of such an order. One whose position is not said
  for 6 s is named, and the trader may acknowledge it after a look at the broker's own
  terminal. Until then, or until the switch is cleared, its flatten stays owed, also
  over a lost link: a position opened there meanwhile is closed too.
- Every exit and every protective set is sized when it is sent, never larger than the
  position corrected by the reported fills it does not include. A close also leaves
  out what an earlier close there may still take, and is not sent if that is all. If that position is
  `inferred`, the trader reads that it may already be closed; without `net`, that it
  may be open. When `net` becomes unknown, a waiting exit that is not a flatten is
  dropped, and the trader is told. An exit that would not reduce the open position is
  not sent, except a flatten, which still cancels.
- Whenever an order of a protective set, sent or held back, could fill more than the
  open position or is on the wrong side for it, whatever changed the position, the
  core cancels the set and, once that is final, sends one for what is open; at a
  flat position it sends none. For a set of two orders, which the venue may still be
  correcting, it acts when this still holds 2 s after the last report of that set.
  At an `inferred` 0 the stop is kept, and the notice stays while it is live. So it is
  at a 0 that no fill explains, after a lost link for one.
- A new size takes the stop away for a round trip. So the earlier set stays until an
  entry that adds to the position is final, unless it is larger than what is open. A
  close goes first: the set is cancelled once that is final and the position was read,
  and the new one follows at once. The target is cancelled before the stop; one whose
  cancel is refused or unanswered does not hold back that of a stop larger than the
  position.
- When the chart leaves a contract where a set rests beside an order that may close
  the position, the trader reads that the set can open one afterwards.
- A stop that triggered and rests is cancelled together with the close that leaves
  beside it. A position that turned loses the old set and inherits none of its levels.
  While an order on the wrong side still rests, the trader reads that it can add to the
  position, and no entry goes out.
- It sends no protective set while an exit waits, or while a sent one is unanswered
  or has an order that is not final, unless the trader acknowledged it. An
  acknowledgement given while a flatten is not answered, for 6 s at most, is not taken:
  it frees no set, shortens no wait and removes no notice, and has to be given again.
- An open position without a working stop is shown as unprotected; one whose working
  stops cover less than its size, or whose triggered stop rests unfilled, as not
  fully protected. If a cancel or a new set is refused or unanswered, or cannot be
  sent, the core says so and does not retry by itself.
- It shows a `sent: false`, names the orders a `flatten_result` left, and says that an
  `"unknown"` one may still execute. A plugin that declared `flatten_cancels: "all"`
  gets no entries, only exits. A flatten or the kill switch there still cancels
  orders placed by hand.
- When the session ends, a waiting exit is dropped, and the trader is told. Before it
  sends `shutdown`, the core waits for the answer to a flatten, 6 s at most, and 7 s at
  most for a waiting exit to go out and a close to be answered. After `shutdown` it sends
  no exit, stop or target: a press is refused, and a set still owed goes in the next
  session.

### Accepted Risks

- The account may change between the comparison and the broker. A plugin whose send
  call can name the account does so.
- An exit not known to have ended after 6 s, or one the kill switch did not wait for,
  may execute beside the next one and reverse the position. A flatten leaves out what
  that one covers for 12 s (rule 11), except one sent before a plugin restart that the
  plugin does not know of.
- A close is sized without the orders that rest: one that fills beside it on the same
  side may, together with it, exceed the position and reverse it.
- A protective order may fill beside a close until its cancel is confirmed, which may
  never happen.
- A flatten or the kill switch at a position without `net` cancels the orders rule 6
  lets it, stops included and, with `flatten_cancels: "all"`, those placed by hand
  too. Unless one broker call closes the whole position, it closes nothing: what is
  open then has no stop.
- What a flatten leaves to an earlier close stays open if that close never fills, until
  the next request. A close older than 12 s may still fill beside the new one and
  reverse the position.
- A plugin that infers a position of 0 while the account holds one: the core sends no
  close, and a flatten closes only what the plugin infers. That position can be
  closed only at the broker's own terminal, and the trader is told so.
- A core that ends within the 2 s of a flatten's cancels, or before it sends the set
  that replaces one, may leave the position without its stop. So may one that ends
  between the fill of an entry and its set: the levels are lost with it, and the next
  start shows a position without a stop, for that is all it knows.
- A stop whose cancel the venue refuses or never answers may rest with nothing open and
  open a position. The core asks once, names the order, says so, and sends no entry
  meanwhile.
- A position may include a fill that is reported later. When the core has taken a
  position as the plugin said it, it shows a later fill of an order it knew then and
  books nothing for it. The result is counted once, from the change of the position,
  at a price the core estimates. Fills on both sides before the next complete snapshot
  may be a round trip that the position does not show: the trader reads that a result
  could not be read and the day's loss may be higher. A round trip made elsewhere in
  that time is not seen at all.
- A core that restarts may forget an unknown order the broker does not list. If it
  executes later, it shows as a position nobody pressed for, or reverses one that is
  open by then.

### Conformance

`crates/plugin-conformance` checks a running plugin against these rules. A plugin's
own tests implement its `Broker` trait over a fake broker and run every scenario with
the default limits, which are the ones above; `fake-exec-plugin` in that crate passes
them all.

Passing is not proof of every rule. No scenario covers:

- a position already open when the session starts;
- a closing order of a flatten that the broker rejects;
- an exit not sent within 6 s of its arrival while the link is up (rule 10);
- `stop_limit` in an amend at a plugin with `stops: "market"`;
- the cancels and closing orders inside a venue's own flatten call, or a second such
  call beside an earlier one;
- a return to an account the plugin left before;
- an order missing from a snapshot after the link returns, a lagging position that is
  inferred but not corrected, or a repeated `flatten_result` whose content changed.

A limit of 6 s is judged with 2 s to spare.

### Examples

One session in order, one line per message; repetitive reports are left out and
`request` numbers are short.

```json
{"type":"hello","protocol":1,"plugin_id":"example-broker","version":"0.1.0","secret":"per-run-secret","execution":{"version":1,"venue":"Example Broker","stops":"limit","linked_exits":true,"flatten_cancels":"own"}}
{"type":"exec_link","up":true}
{"type":"exec_account","login":100200,"server":"example-server","company":"Example Broker","trade_mode":"demo","margin_mode":"netting","balance":"10000.00","currency":"BRL"}
{"type":"exec_status","entries":"allowed"}
{"type":"exec_watch","symbol":"WINZ26"}
{"type":"position_report","symbol":"WINZ26","inferred":true}
{"type":"position_report","symbol":"WINZ26","net":"0","inferred":false}
{"type":"quote_reference","symbol":"WINZ26","timestamp_ms":1798000000000,"last":"168050"}
{"type":"order_place","account":{"login":100200,"server":"example-server","trade_mode":"demo"},"id":"k7f2-1","symbol":"WINZ26","side":"buy","kind":"limit","role":"entry","quantity":"2","price":"168000"}
{"type":"order_report","id":"k7f2-1","own":true,"venue_ref":"998876","symbol":"WINZ26","side":"buy","kind":"limit","role":"entry","status":"partially_filled","quantity":"2","filled":"1","avg_price":"168000","price":"168000"}
{"type":"order_cancel","account":{"login":100200,"server":"example-server","trade_mode":"demo"},"request":1,"id":"k7f2-1"}
{"type":"order_report","id":"k7f2-1","own":true,"venue_ref":"998876","symbol":"WINZ26","side":"buy","kind":"limit","role":"entry","status":"filled","quantity":"2","filled":"2","avg_price":"168000","price":"168000"}
{"type":"request_result","request":1,"ok":false,"text":"Order already filled."}
{"type":"position_report","symbol":"WINZ26","net":"2","avg_price":"168000","inferred":false}
{"type":"protect_place","account":{"login":100200,"server":"example-server","trade_mode":"demo"},"stop_id":"k7f2-2","target_id":"k7f2-3","symbol":"WINZ26","side":"sell","quantity":"2","stop_price":"167800","stop_limit":"167750","target_price":"168400"}
{"type":"order_amend","account":{"login":100200,"server":"example-server","trade_mode":"demo"},"request":2,"id":"k7f2-2","stop_price":"167900","stop_limit":"167850"}
{"type":"request_result","request":2,"ok":true}
{"type":"exec_snapshot_request","request":3,"symbol":"WINZ26"}
{"type":"exec_snapshot","request":3,"symbol":"WINZ26","orders":[{"id":"k7f2-2","own":true,"venue_ref":"998877","symbol":"WINZ26","side":"sell","kind":"stop","role":"stop","status":"working","quantity":"2","filled":"0","price":"167850","stop_price":"167900","triggered":false},{"id":"k7f2-3","own":true,"venue_ref":"998878","symbol":"WINZ26","side":"sell","kind":"limit","role":"target","status":"working","quantity":"2","filled":"0","price":"168400"}],"position":{"symbol":"WINZ26","net":"2","avg_price":"168000","inferred":false},"complete":true}
{"type":"flatten","account":{"login":100200,"server":"example-server","trade_mode":"demo"},"request":4,"symbol":"WINZ26"}
{"type":"order_report","id":"k7f2-2","own":true,"venue_ref":"998877","symbol":"WINZ26","side":"sell","kind":"stop","role":"stop","status":"cancelled","quantity":"2","filled":"0","price":"167850","stop_price":"167900","triggered":false}
{"type":"flatten_result","request":4,"sent":true,"orders":[{"id":"flatten-4","own":false,"venue_ref":"998879","symbol":"WINZ26","side":"sell","kind":"market","role":"close","status":"working","quantity":"2","filled":"0"}]}
{"type":"order_report","id":"flatten-4","own":false,"venue_ref":"998879","symbol":"WINZ26","side":"sell","kind":"market","role":"close","status":"filled","quantity":"2","filled":"2","avg_price":"168100"}
{"type":"position_report","symbol":"WINZ26","net":"0","inferred":false}
{"type":"exec_status","entries":"blocked","sentence":"Order entry is not available."}
{"type":"order_place","account":{"login":100200,"server":"example-server","trade_mode":"demo"},"id":"k7f2-4","symbol":"WINZ26","side":"buy","kind":"stop","role":"entry","quantity":"2","stop_price":"168500","stop_limit":"168550"}
{"type":"order_report","id":"k7f2-4","own":true,"symbol":"WINZ26","side":"buy","kind":"stop","role":"entry","status":"rejected","quantity":"2","filled":"0","price":"168550","stop_price":"168500","text":"Order entry is not available."}
{"type":"shutdown"}
```
