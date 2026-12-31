# QuantickBridge wire protocol (schema 1)

Newline-delimited JSON (NDJSON, UTF-8) over a local TCP socket. The **bridge
dials out** (MQL5 sockets are client-only); the quantick feed listens
(default `127.0.0.1:9100`, loopback only: any other address is refused). One
connection = one session.

Almost everything travels bridge → feed: the terminal volunteers ticks, book
images, candles and heartbeats, and the feed only listens. The one exception is
history the chart has scrolled past the start of — nothing volunteers that,
because nothing knows the trader wants it until they ask. So a bridge may
declare `history_paging` in its hello, and a bridge that does gets written to:
one `load_older` line in, one `history_start` … `history_end` block back.

**A bridge that does not declare it is never written to.** This is not
politeness: a peer that never reads fills its receive buffer, and in the Expert
Advisor a full buffer eventually blocks the terminal thread that sends ticks —
so a chart asking for history would stop the chart. Silence is a hard "do not",
not "probably fine to try".

**One port carries one symbol.** A listener serves a single session at a time
and refuses the `hello` of any other symbol, so streaming several symbols means
several listeners, each on its own port with its own bridge (quantick:
`[metatrader.ports]`; EA: `InpPort`).

Two bridges implement it — `quantick_bridge.py` (outside the terminal, via the
official Python package) and `QuantickBridge.mq5` (inside it) — and the feed
accepts either without knowing the difference. The protocol is the contract;
the bridges are interchangeable.

The executable counterpart of this document is
`crates/feed-mt5/src/protocol.rs` — its tests parse the verbatim lines shown
here. If you change one, change all three.

## Session shape

```
hello                        exactly once, first line
backfill_start               optional block, at most once, right after hello
  tick × N                   historical ticks (CopyTicks)
backfill_end
rates_start                  optional block, at most once per interval, after backfill_end
  rate × N                   batched historical candles (CopyRates)
rates_end
tick | book | heartbeat | settlement × …  live, until the session ends
bye                          optional clean goodbye
```

and, interleaved with the live phase, on a bridge that declared
`history_paging`:

```
                             ◀─ load_older            feed → bridge, one at a time
history_start                one block per request, in order
  tick × N                   older than the request's `before_ms`, ascending
history_end
```

The feed keeps **one request outstanding at a time** and answers a click that
arrives while one is in flight by dropping it, so a bridge never has to
correlate replies with requests — the next block it sends is always the answer
to the last line it read. A session that ends holding a request is answered
with an empty block by the feed itself; the trader's spinner stops either way.

A session lasts until the connection ends; the feed then goes back to
accepting. While one is being served, **a second connection to the same port is
accepted and closed**, not queued: it gets a short window (250 ms) to send its
`hello` so the feed's log can name the symbol that dialed the wrong port, then
the socket is closed with no reply — the stream is one-way, so a close is the
only answer the protocol has. The served session is untouched. A bridge sees
this as an ordinary disconnect and retries on its own schedule; the feed logs
`MT5_SESSION_BUSY` every time, which is what makes two EAs sharing one
`InpPort` visible instead of looking like a hang.

## Messages

### hello

```json
{"type":"hello","schema":1,"bridge":"quantick-mt5-bridge","bridge_version":"0.2.0","symbol":"WIN$N","broker_symbol":"WINQ26","digits":0,"server_utc_offset_s":-10800,"book_levels":20,"tick_size":"5"}
```

- `schema` — protocol version; the feed refuses a mismatch.
- `symbol` — what this stream is; the feed refuses it if it expects another.
- `digits` — decimal places every price string carries.
- `server_utc_offset_s` — **the honesty field**: MT5 stamps ticks in *server
  wall time encoded as epoch*. True UTC = `time_ms − server_utc_offset_s×1000`.
  Computed live as `TimeTradeServer() − TimeGMT()` (B3: −10800).
- `tape` — *optional*, `"trades"` or `"quotes"`. What the venue actually
  prints. An exchange feed prints executed trades; a broker-quoted CFD prints
  nothing at all — Tickmill's `US500` sent 100 000 consecutive ticks with no
  LAST bit and no volume, and `COPY_TICKS_TRADE` over the preceding five days
  returned nothing. Both bridges decide it by asking the terminal for one trade
  tick in the last 30 days — the window errs long because mislabelling a real
  tape as quotes looks like nothing is wrong. On `"quotes"` the feed charts one synthetic print
  per tick, at the mid, sized 1 (see `crates/feed-mt5/src/map.rs`), and the
  chart withholds everything that would need a traded volume. **Absent means
  `"trades"`**, so a bridge written before this field behaves exactly as before.
- `book_levels` — *optional*. Present only when this session can actually send
  depth (`MarketBookAdd` succeeded): `SYMBOL_TICKS_BOOKDEPTH`, i.e. the most
  levels per side the terminal exposes. **Absent means no book** — either a
  bridge older than schema 1's depth support, or a symbol/account without a
  DOM. The feed reports that instead of drawing an empty heatmap.
- `tick_size` — *optional*, `SYMBOL_TRADE_TICK_SIZE` as an exact decimal
  string. The instrument's real price grid (WIN: `"5"`), so the consumer does
  not render liquidity on rows that can never hold any.
- `history_paging` — *optional*, `true` when this session **reads its socket**
  and answers `load_older`. **Absent means no**, and absent is what every bridge
  written before the back-channel says, so they keep working unchanged: the feed
  never writes to them, and quantick disables the chart's "load older" affordance
  rather than offering a button that returns nothing. See the warning at the top
  for why the feed will not just try.
- `rates` — *optional*, `true` when this session sends the historical candle
  block below. **Absent means no candles**: an older bridge, the Expert Advisor
  (which does not implement them), or `--rates-months 0`. The feed reports the
  absence instead of leaving a time pane waiting for a block that is not coming.
- `deal_counter` — *optional*, `true` when this session stamps its **live**
  ticks with the venue's session deal counter (`deals` below). Only a
  `"trades"` tape whose terminal reports `SYMBOL_SESSION_DEALS`; a quoted CFD
  prints no deals and never declares it. **Absent means no**, which is what
  every bridge written before the field says.

Depth and candle fields are all additive within schema 1: a bridge that predates
any of them still connects and still streams ticks.

### tick

```json
{"type":"tick","seq":1,"time_ms":1784824300802,"sent_ms":1784824300815,"bid":"0","ask":"0","last":"177795","volume":3,"flags":1080}
```

- `seq` — bridge-assigned, monotonic from 1 per session. **Synthetic** (MT5
  has no exchange trade id): good for gap detection, not stable across
  sessions.
- `time_ms` — `MqlTick.time_msc`, in **server time** (see hello).
- `sent_ms` — *optional*, **server time**: when the bridge handed this line
  over. It exists so a late tape can be diagnosed instead of merely noticed.
  A chart can subtract a print's `time_ms` from its own clock and get one
  end-to-end number, and that number cannot tell a terminal that received the
  tick late from a socket that delivered it late — opposite faults with
  opposite fixes. `sent_ms` cuts the chain in two: `sent_ms - time_ms` is the
  delay inside the terminal, and the reader's own arrival minus `sent_ms` is
  the delay on the wire. A bridge may stamp once per batch rather than once per
  tick, so the figure is the instant the *batch* left, never later than the
  line itself. **Absent means an older bridge**: the reader reports the split
  as unavailable rather than inventing a zero. Live prints only — on a backfill
  or paged tick the stamp is honest and the difference is the age of the
  history, not a latency.

  **Two halves, and deliberately not three.** The obvious next cut — what the
  terminal cost against what the bridge's own pump cost — is not on this wire.
  A bridge has no cheap way to ask the terminal "what is the newest tick you
  hold that I have not sent yet", and every approximation of it collapses into
  *time since the last print*, which during a stall equals the delay itself and
  so blames the pump for all of it. A field that names the wrong hop is worse
  than no field. The pump reports its own health where it can actually measure
  it, in the terminal's own log: see `BRIDGE_PUMP_LIMIT` and
  `BRIDGE_SEND_STALLED` in README.md.
- `bid`/`ask`/`last` — price strings with exactly `digits` decimals; `"0"`
  when the feed carries none (B3 history ticks have no quotes).
- `volume` — contracts; `0` on quote-only ticks.
- **Which ticks travel.** On a `"trades"` tape the bridge asks the terminal
  for `COPY_TICKS_TRADE` and sends nothing else: the feed already discards
  every tick without a LAST bit, and on a busy exchange tape those quotes
  outnumber the prints several times over. Sending them cost the one thing the
  tape cannot spare — they share the socket with the prints and delay them,
  and because a book image restamps itself on the way out (see `book`) the
  delay is invisible in the depth map and fully visible in the bubbles, which
  drift left of the tape's edge until they fall off it. On a `"quotes"` tape
  every tick still travels: there the quotes *are* the data.
- `deals` — *optional*, the venue's **session deal counter**
  (`SYMBOL_SESSION_DEALS`) as the bridge read it for the pump round that
  fetched this tick. MetaTrader folds every fill an aggressor took at one
  price into a single tick and keeps no count per tick — on B3's mini index,
  2026-09-03, 5 821 205 session deals arrived as 1 774 869 ticks, volume
  matching to within 61 contracts — so this running total is the only deal
  count there is. **Read once per round, after the round's ticks were
  fetched**, so it is at or past every print it stamps; every tick of a round
  carries the same number and the feed keeps one sample per change. **Live
  ticks only**: a history or paged tick has no reading of its own, and
  stamping today's total on yesterday's print would attach a fact to a tick
  it is not about. **Absent means no reading** (history, an older bridge, a
  session whose hello said `deal_counter: false`), never zero. Consumers cut
  deal bars from it — see `crates/engine/src/deals.rs` for the join.
- `flags` — raw `MqlTick.flags`: BID=2 ASK=4 LAST=8 VOLUME=16 BUY=32 SELL=64.
  Real feeds set undocumented extra bits (B3 sets 1024); consumers must mask,
  not reject. **Known pathology**: some B3 brokers set BUY on every tick —
  the feed's tick-rule side policy exists because of this (verified
  2026-07-23 on WIN$N: 100% of live and history ticks carried `flags=1080`).

### book

```json
{"type":"book","seq":7,"time_ms":1784824300802,"bids":[["177795","3"],["177790","12"]],"asks":[["177800","5"]]}
```

One **complete image** of the Depth of Market. MT5 has no incremental book
protocol: `OnBookEvent` fires and `MarketBookGet` returns the whole visible
DOM, with no update ids of any kind. The feed diffs successive images into the
snapshot-plus-delta form the rest of quantick speaks
(`quantick_orderbook::SnapshotDiffer`).

- `seq` — bridge-assigned, monotonic from 1 per session, **independent of tick
  `seq`**. Only for detecting images lost in transport; a gap makes the feed
  open a new capture generation rather than diff across an unobserved moment.
- `time_ms` — server time (see hello): the bridge's millisecond server clock
  plus the largest lead the newest quote's `SYMBOL_TIME_MSC` has shown over
  it. The book timeline keeps moving when quotes go quiet, and never falls
  behind a quote when the host clock trails the terminal's.
- `bids`/`asks` — `["price","quantity"]` pairs, exact decimal strings, in
  whatever order the terminal returned them (the feed sorts and sums
  duplicates). Prices carry `digits` decimals.
- Limit levels only. `BOOK_TYPE_*_MARKET` rows are orders waiting to cross,
  not resting liquidity, and the bridge excludes them.
- Changed images are sent at most every `InpBookMinIntervalMs` (default 20 ms).
  Both bridges also read and resend unchanged available DOM every 50 ms. Each
  resend is a fresh observation that the book still stands: the feed publishes
  it as an empty delta at the image's `time_ms`, at most one per 20 ms of book
  time, so the book clock reaches it without a level changing. An older bridge
  resends every five seconds and is still understood; its book clock just
  moves only on changes in between.

One empty side is legitimate (auction, halted book). An image with no resting
liquidity on either side does not establish a live book. MT5 depth capture
stops loading after ten seconds without a usable initial image and reports
`disconnected` / `no_depth_signal`; after a live image, thirty seconds without
a usable image reports `disconnected` / `stale_depth`. These are book-only
offline states, not a claim that the market is closed or the terminal lost.
Capture changes and deadlines are checked once per second: capture detection
and expiry can each add up to one second to the initial wait, and expiry can
add up to one second to the stale limit. The next valid image starts a fresh
snapshot automatically; there is no reconnect or resubscription loop. The Python bridge probes an empty DOM once
per five seconds while ticks and history continue. A **crossed**
image (best bid ≥ best ask) is real during B3's pre-open auction; the feed
rejects and counts it, keeping the last uncrossed image.

### rates_start / rate / rates_end

```json
{"type":"rates_start","interval_ms":60000,"count_hint":129600}
{"type":"rate","bars":[[1784824260000,"177790","177850","177780","177800","1234"],…]}
{"type":"rates_end"}
```

Historical candles, so a time pane opens with months of context rather than
with the tick window. Sent **once, after `backfill_end`**, by a bridge whose
hello declared `"rates": true`; the transport is one-way, so this block arrives
unasked and the feed holds it until something requests it.

- `interval_ms` — what each candle covers. `60000` (M1) is the intraday base:
  one series, resampled locally to whatever the pane shows, which is the only
  contract a push-only transport can keep. A second block at `86400000` (D1,
  `--rates-daily-years`, five by default) follows the M1 one, so a daily,
  weekly or monthly chart reaches years back; the feed holds each block beside
  the other and answers a request at the interval it asks for, falling back to
  M1 when no D1 block came. A D1 candle opens at the **server's** midnight;
  quantick buckets in UTC and places each one in the UTC day holding most of
  it (its midpoint), which is exact for a session that trades inside one UTC
  day and the nearest day otherwise.
- `count_hint` — *optional*, like `backfill_start`'s.
- `bars` — `[time_ms, open, high, low, close, volume]`, ascending. `time_ms` is
  the **bucket start in server time** (see hello), prices are decimal strings
  with `digits` decimals, and volume is a decimal string.
- **Volume follows what the venue prints.** An exchange tape reports traded size
  (`real_volume`); a broker-quoted CFD prints nothing at all and reports its
  tick count instead — the same one-synthetic-unit-per-tick the live path
  charts for that instrument (see `tape`). The `BRIDGE_RATES_SENT` log line
  names which was used, and counts the per-bar substitutions in
  `fell_back_to_tick_volume`: a tape instrument whose terminal reported no real
  volume on some bars is a different chart from one that reported it on all of
  them, and once the bars are drawn the two look identical.
- No aggressor split exists in a MetaTrader candle. The feed puts half the
  volume on each side, so total volume stays exact and delta is identically
  zero — read as *not measured*, never as a balanced market.
- Candles the terminal reports with no volume are dropped by the feed, never
  emitted: an empty bucket is a gap, and a carried-forward price would be an
  invented one.

**Why a batch per line.** A `rate` message carries many candles because the
alternatives both fail. One candle per line spends the block in newline framing
— 130 000 lines for a quarter. The whole block on one line breaks the 64 KiB
line cap, which does not truncate the line but *ends the session*. So a batch is
bounded at **300 candles**: a row is a ≤20-character timestamp plus five quoted
decimals of at most 22 characters, separators included — under 150 bytes even
for an instrument quoting eight integer and eight fractional digits. Three
hundred of those is ~44 KiB, about two thirds of the cap.
`rates_line_stays_under_the_cap` in `crates/feed-mt5/src/protocol.rs` pins it,
and `MAX_BARS_PER_RATE_LINE` appears on both sides of the wire.

**Why the bridge pages, and why the block can be shorter than asked.** The
terminal validates a `CopyRates` request's *potential* bar count against its
"Max bars in chart" setting and returns a hard error rather than truncating to
what it will serve. Probed 2026-08-03 against a terminal capped at 100 000: a
90-day M1 range is 129 600 potential slots and came back
`(-2, 'Terminal: Invalid params')`, while the same call over a single day
returned its 563 bars. The bridge therefore walks backwards in counted pages,
merging by bar time — and because its page size is itself a value the Max-bars
dialog offers, a page the terminal still refuses is halved and retried rather
than trusted to be small enough. Two consequences are visible on
the wire: the block is assembled from several terminal calls, so a page failing
partway delivers the newer part rather than nothing; and a young contract simply
has less history than was asked for. `BRIDGE_RATES_SENT` reports
`requested_span_days` against `covered_span_days` so the second case reads as a
fact about the instrument rather than as a bug.

`rates_end` carries **`partial: true`** when the bridge knows the block is short
of what was asked: a page failed after others had landed, the walk hit its page
budget, or the block was clipped to `--rates-max-bars`. **Absent means
complete**, so a bridge predating the field is unaffected. Note what the flag is
*not*: a contract younger than the request has fewer candles and is still
complete — that case shows up as `covered_span_days` below `requested_span_days`,
and the two facts are separate on purpose. The feed sets it too when its own
per-block cap clips the series, so either side knowing is enough.

A block that never reaches `rates_end` is discarded whole rather than delivered
short: a candle series with a hole in it reads as a market that stopped trading.
The next session re-sends it.

### heartbeat

```json
{"type":"heartbeat","seq_last":42,"time_ms":1784824301000,"ticks_sent":42,"server_utc_offset_s":-10800}
```

Sent every ~5 s. Refreshes the offset (DST-safe). A feed hearing nothing for
its read timeout (default 30 s) presumes the bridge dead.

### settlement

```json
{"type":"settlement","price":"171750","time_ms":1784824301000}
```

The terminal's `SYMBOL_SESSION_PRICE_SETTLEMENT`, the reference a tab
measures the day's change from, read at `time_ms` (server time). Sent once the
opening backfill is out, then whenever the value **or the server day** changes
(checked every heartbeat).

- `price` — *optional*, an exact decimal string at the precision the terminal
  holds (it may carry more decimals than `digits`), trailing zeros trimmed.
  **Absent means none**: the terminal reports no settlement.
- `time_ms` — when the reading was taken, server time.

quantick holds the first reading of a server day as the reference for prints
**from `time_ms` to the end of that server day**, and for no others. A print
before the reading may belong to the session the settlement closed — B3
publishes it after the close. A value that changes later the same server day is
that day's own settlement, so it holds for **the next server day** only, from
its midnight, while the earlier reading keeps covering the rest of its day. An
unchanged price said again on a new day keeps a window already held for that
day, and otherwise holds from its reading. A reading without a price, and
every new `hello`, withdraws every one held: the tab then shows no day's change
rather than one against another session's price. A bridge older than the
message sends none, and quantick shows no change.

### backfill_start / backfill_end

```json
{"type":"backfill_start","count_hint":500}
{"type":"backfill_end"}
```

Bracket the historical block. An empty block still sends both markers —
`backfill_end` is the "history is done" signal.

**What the block covers is the bridge's business, not the feed's.** The two
bridges answer this differently, and the hello does not say which — a consumer
must read the block it gets rather than assume a width.

`quantick_bridge.py` sends **the trading session the tape is in, from its first
print**, whatever the clock reads. It finds the newest print the terminal holds
and walks back until the prints stop for longer than an hour; a stretch that
quiet is the market having been closed, read off the tape rather than from a
session calendar. `--backfill-minutes` is the width of the *first* ask only, so
a trading market answers in one call; it no longer decides where the day
starts, because a span in hours cannot — the same twelve hours cover a whole
session at 18:30 and cut five hours off it at 22:10.

On a liquid contract that block is too large to arrive at once: a real B3 mini
index session is 1 525 621 prints and 227 MB. So the bridge sends the **newest
slice** as `backfill_start`/`backfill_end` — the chart has bars within a second
— and the rest of the session follows it in `history_start` blocks marked
`"opening": true`, newest-first, while the live tape keeps flowing between
them. See *history_start / tick / history_end* below.

`QuantickBridge.mq5` still sends a window of `InpBackfillMinutes` (30 by
default), moving that window's *end* from the clock to the tape when the
clock's own window holds nothing: outside a session, `now` names hours in which
nothing printed, while the terminal still holds the last session on disk. The
block is then the newest session there is,
and the feed charts it exactly as it charts any other backfill — the ticks
carry their real timestamps, so how far behind they are is something the chart
reads off them rather than something this protocol has to say. A symbol the
terminal has never held is still an empty block; the search finds history, it
does not invent any.

### load_older (feed → bridge)

```json
{"type":"load_older","count":2000,"before_ms":1784824300802}
```

The only message that travels this way. Sent when the trader asks the chart for
more history than it holds, and only to a session whose hello declared
`history_paging`.

It is also sent unasked once per reconnect. A session that opens on a chart
which already holds prints leaves a hole between the last of them and its own
backfill block; the feed fills it from the opening slices and, when those do
not reach back far enough, from `load_older` pages below them, holding the
live tape until the hole is charted: for as long as the bridge keeps
answering, up to three minutes, and twenty seconds without an answer at most.
A bridge answers these exactly like a click — nothing on the wire says who
asked, so the feed never has two requests out at once — and a bridge that does
not page leaves the rest of the hole marked as a gap.

Keep at most one request outstanding. The Python bridge logs and ignores an
extra command while busy; it preserves the admitted request and its cursor.

- `count` — how many ticks the chart wants. A bound, not a promise: the bridge
  sends what the terminal has and says so with `history_end`. A bridge should
  cap it against its own limit (the Python bridge: 200 000) rather than trust
  it — the number comes from a field a trader can type into.
- `before_ms` — **exclusive** upper bound, in server time (see hello): the
  timestamp of the oldest tick the chart holds. Every tick in the answer must be
  strictly older. Server time because every other timestamp in this protocol is;
  quantick converts from UTC on the way out, where the live offset is tracked.

Note the unit mismatch the bridge has to absorb: `CopyTicksRange` takes whole
seconds, so a bridge asking for `before_ms / 1000` would drop every tick sharing
that second and one asking for the second *containing* it must filter the
surplus by millisecond. The Python bridge rounds the range outward and filters
(`walk_back`); the feed drops any overlap that survives anyway, because two
implementations of one boundary is one too many to trust.

### history_start / tick / history_end

```json
{"type":"history_start","count_hint":2000}
{"type":"history_end","exhausted":true,"scanned_to_ms":1784824200000}
```

The answer to one `load_older`. The ticks between the markers are ordinary
`tick` messages — same shape, same `seq` counter, continuing monotonically — so
the mapping stays one code path. They are *history*, and the markers are the
only thing that says so.

#### The opening variant

```json
{"type":"history_start","count_hint":50000,"opening":true}
{"type":"history_end","opening":true,"remaining":29}
```

The same block, sent for a different reason: not the answer to a click, but the
rest of the trading session arriving behind the slice the chart opened on.
`opening` is absent-means-false, so a bridge predating it keeps meaning what it
always did.

The distinction is not cosmetic, because the two settle different debts. A
block the consumer **asked** for owes it exactly one reply, and settling that
is what stops a spinner. A block marked `opening` answers no request and must
settle nothing — otherwise a trader who pressed *load older* while the morning
was still filling in would have their press answered by history they never
asked for, and the real answer would arrive with nobody waiting for it.

`remaining` counts the opening blocks still to come, so a chart can say how
much of the session is left instead of showing a spinner of unknown length. It
is never a promise: a session can end mid-fill. `exhausted` and `scanned_to_ms`
are meaningless on an opening block and are not sent — it searched nothing, the
ticks were already in hand.

**An older feed degrades rather than breaks.** The bridge cannot know which
version it is talking to, so it slices unconditionally. A feed that does not
know the flag sees each slice as a page nobody asked for and drops it, which is
what it has always done with those — so the chart opens on the newest slice and
simply does not fill in behind it. The trader gets less history than they
should and reaches the rest with *load older*; nothing is mis-charted, and no
spinner is left running, because those blocks settle nothing either way.

Deliberately **not** `backfill_start`/`backfill_end`. That block is the session's
opening window: it arrives unasked, exactly once, and lands at the front of an
empty chart. This one arrives on demand, repeatedly, and lands *before*
everything already charted. A bridge that reused the backfill markers would have
quantick prepend the opening window on every reconnect and append a paged block
to the live tape.

- `count_hint` — *optional*, like `backfill_start`'s. The Python bridge gathers
  one terminal window per loop turn, including cold floor discovery, while
  live ticks, book images and heartbeats continue between turns. It sends
  `history_start` only when the page is ready, followed by the entire page and
  `history_end` without interleaving live ticks. Every tick between those
  markers is history. A bridge that announces before searching must keep the
  connection alive with heartbeats and must not send live ticks inside the
  block. The read timeout measures silence, not total request duration.
- `scanned_to_ms` — *optional*: the oldest instant the search actually
  **reached**, in server time. Not the oldest tick sent — the two come apart
  constantly, and the difference is what keeps paging moving.

  A stretch of quote-only ticks maps to no trades at all; a window over a closed
  market holds nothing to begin with. In both cases the block is empty while the
  search moved hours. A consumer paging from its oldest *trade* would then ask
  for the identical window on the next click, forever — a trader clicking into a
  pre-open session would never get past it. quantick pages from this instead,
  falling back to its oldest trade when the field is absent (which is what a
  bridge predating it gets, unchanged).

  Report only what was **delivered**. A bridge that found more than `count` and
  trimmed the surplus has not delivered what it searched past, so it reports the
  oldest tick it actually sent — otherwise the consumer skips over history that
  never crossed the wire.
- `exhausted` — *optional*. `true` means the terminal has **nothing older at
  all** for this symbol: the walk reached the first tick the terminal holds.
  **Absent means "there may be more"**, so a bridge that cannot tell simply
  never claims the end and the trader keeps a live button.

  Same trimming rule as `scanned_to_ms`: a walk that reached the terminal's
  floor but trimmed its surplus has **not** delivered the end of the tape, and
  must not claim it. Both halves are needed — the floor reached, and nothing
  dropped.

  An empty block is *not* by itself the end either, and must not be sent with
  `exhausted` on that basis. A page that failed, or one that crossed a weekend
  without finding anything, returns nothing and has plenty older behind it —
  and **`exhausted` really does retire the button**: quantick withdraws the
  `history_paging` capability on it, so the chart's "load older" greys out until
  the next session's hello re-publishes it. That is the right answer for a tape
  that has genuinely run out, and the one mistake here that cannot be undone by
  clicking again.

An empty block still sends **both** markers. `history_end` is what stops the
chart's loading indicator, exactly as `backfill_end` is what resolves its
opening load.

### bye

```json
{"type":"bye","reason":"deinit"}
```

Clean goodbye (EA removed, terminal closing). Anything after it is ignored.

## Error handling contract

- Unknown **fields** in a known message: ignored (forward compatibility).
- Unknown message **type** / malformed line / invalid UTF-8 line: the feed
  skips and counts it (`MT5_UNDECODABLE_LINE`), the session survives.
- A line longer than **64 KiB** (orders of magnitude above any protocol
  line): the session is dropped (`MT5_LINE_TOO_LONG`) — an unbounded buffer
  would let any local process exhaust the feed's memory.
- Wrong first message, schema or symbol mismatch: session refused, feed keeps
  listening.
- A connection arriving while a session is being served: refused and closed
  (`MT5_SESSION_BUSY`), the running session unaffected.
- A session that dies mid-backfill, or mid-candle-block, discards the partial
  block; the next connection re-sends it.
- A session that dies mid-**page**, or holding a request it never sent, has that
  request answered with an empty block by the feed. The request is *not*
  replayed against the next session: it names a cursor that session never sent.
- A `history_start`/`history_end` block nobody asked for is collected and
  discarded rather than charted — its ticks are history, and charting history at
  the front of the live tape is the one outcome worse than dropping it.
- A `load_older` a bridge cannot parse is skipped and counted
  (`BRIDGE_UNDECODABLE_COMMAND` / `BRIDGE_MALFORMED_COMMAND`), the session
  survives. One unreadable click must not cost the trader their tick stream —
  but note the consequence: no block comes back, so the feed's request stays
  outstanding until the read timeout ends the session and answers it empty.
- A `rate` batch arriving outside a `rates_start`/`rates_end` pair is dropped
  and counted: it has no declared interval, and guessing one would misdate
  every candle in it.

## Compatibility

Schema 1 grows by optional fields and optional message types rather than by
version bumps, so the two sides can be upgraded independently:

- **New bridge, old feed.** The candle block is unknown to a feed that predates
  it, so it lands in the existing "unknown message type" path: skipped and
  counted per line (`MT5_UNDECODABLE_LINE`), session unharmed. Batching keeps
  the cost of that visible-but-harmless case small — a quarter of M1 candles is
  ~440 warnings rather than 130 000.
- **Old bridge, new feed.** No `rates` in the hello, so the feed reports no
  candle history and the time pane says so rather than waiting. No
  `history_paging` either, so the feed never writes to the socket and the chart
  disables "load older" — the behaviour that build had before the back-channel
  existed, unchanged.
- **New bridge, old feed.** A feed predating the back-channel never sends
  `load_older`, so the bridge's reader simply never has anything to read and its
  `history_start`/`history_end` path never runs. The extra hello field lands in
  the "unknown fields are ignored" rule.

## Execution channel (exec schema 3)

A second, separate socket that carries orders to the terminal and the
account's state back. It is not part of the feed session above: its own port
(`[broker.metatrader] exec_port`, default `9180`), its own process
(`quantick_bridge_exec.py`), its own schema number. The executable counterpart
is `crates/broker-mt5/src/wire.rs`; its tests parse the example lines below.

**Quantick listens and the bridge dials**, as on the feed socket, and here it
is a security property rather than an MQL5 limitation: a local process that
dials quantick's port can at worst show it a false account, while a bridge that
listened would place orders for any local process that connected. Quantick
binds `127.0.0.1` only.

**The bridge proves this run's secret first.** Loopback does not say which
local process dialed, so each quantick run draws 32 random bytes and writes
them, as 64 lowercase hex characters, to `mt5-exec-<pid>-<n>.secret` (`<n>`
counts the run's broker connectors, each owning its own file) in the same
private per-user directory as the control-plane descriptor (owner-only mode
or ACL). Quantick passes the file's path to the bridge it launches as
`--secret-file`, never the secret itself; a bridge started by hand takes the
path quantick logs as `MT5_EXEC_SECRET_PUBLISHED`. The bridge's first line on
every connection is the hex alone:

```
3f9c…64 hex characters…a1
```

Quantick compares it in constant time. A connection whose first line is
anything else, that sends no line, or that has not sent the whole line within
2 seconds (or sends more than 128 bytes without a line end) is closed. It is
never written to, and nothing it sent is read as a bridge line. Quantick
logs `BROKER_EXEC_BRIDGE_REFUSED` and takes the next connection. When the
secret cannot be published, quantick does not listen at all. The secret stops
impersonation, not denial of service: connections are checked one at a time,
so a local process that keeps dialing can delay the real bridge, never act
as it.

Prices and volumes travel as **decimal strings** both ways (`"124900"`,
`"2"`); a protective price that is absent is `null`, never `0`.

### Session shape

```
<secret hex>                 bridge → quantick, first line, not JSON
exec_hello                   bridge → quantick, exactly once, next line
  ◀─ watch                   quantick → bridge: the symbol to report
reply | state × …            until the session ends
  ◀─ submit | cancel | modify | sltp | close | halt | resume
bye                          optional clean goodbye
```

### exec_hello

```json
{"type":"exec_hello","schema":3,"bridge":"quantick-mt5-exec-py","bridge_version":"0.1.0","instance":"9f1c","halts_by_account":true}
```

`instance` is unique per bridge process. Quantick compares it across
reconnects: the same instance still remembers every reply it gave (see
*Idempotency*); a different one does not. A hello with another `schema` is
never written to.

### Requests (quantick → bridge)

Every request carries `id`, a string unique across quantick runs (a per-run
tag plus a counter). Order requests also carry the configured `magic` and
`deviation` (points), and `comment` is the request id, so the terminal's own
history shows which request placed what.

Every request but `watch`, `halt` and `resume` carries `expires_ms`, Unix milliseconds on the
machine both ends share: the earliest moment quantick could declare the link
lost for its silence and stop waiting for the answer. The bridge refuses a
request it reaches at or after that moment, without calling `order_send`
(`retcode` `null`, `error` saying it expired), so a bridge that hung and
woke on the same socket never executes what quantick already reported as of
unknown outcome. Quantick sends no order request before it has been handed
the time.

Those requests also carry `account`, the login and server the request was made
for. While another is logged in, or none can be read, the bridge sends nothing
and answers `retcode` `null`, `code` `account.other` or `account.unread`, and
`logged_in`, the account it read or `null`. It looks before it reads anything
for the request and again right before `order_send`. `exit`, `true` or left out,
marks one that takes risk off: while the account cannot be read it is looked
for up to three times, 100 ms apart. Only the reading is repeated, never the
send. After a wait the order is built again: a stop may have filled meanwhile.
`"account":null` is refused.

`account`, `logged_in` and each account of a halt also carry `trade_mode`
(`demo`, `contest`, `real`), left out while not read: a demo and a real account
may share login and server. Two modes that differ are two accounts; a side
without one parts none. While the terminal's mode cannot be read, a `submit`,
and a `modify` without `exit`, are refused with `account.unread`.

Without the field, as from an older quantick, the request is served as before;
an older bridge ignores it. The terminal can still change account between the
last look and `order_send`: that gap cannot be closed from here.

```json
{"type":"watch","id":"a1b2-1","symbol":"WINZ26","halts_by_account":true}
{"type":"submit","id":"a1b2-2","symbol":"WINZ26","side":"buy","kind":"market","volume":"2","sl":"124800","tp":null,"magic":7710001,"deviation":10,"comment":"a1b2-2","expires_ms":1763380806000,"account":{"login":1234567,"server":"Broker-DEMO"}}
{"type":"submit","id":"a1b2-3","symbol":"WINZ26","side":"sell","kind":"limit","volume":"1","price":"125300","sl":null,"tp":null,"magic":7710001,"deviation":10,"comment":"a1b2-3","expires_ms":1763380806000,"account":{"login":1234567,"server":"Broker-DEMO"}}
{"type":"cancel","id":"a1b2-4","order":601,"expires_ms":1763380806000,"account":{"login":1234567,"server":"Broker-DEMO"},"exit":true}
{"type":"modify","id":"a1b2-5","order":601,"price":"125250","sl":null,"tp":"124900","expires_ms":1763380806000,"account":{"login":1234567,"server":"Broker-DEMO"}}
{"type":"sltp","id":"a1b2-6","symbol":"WINZ26","position":77,"sl":"124800","tp":"125400","magic":7710001,"expires_ms":1763380806000,"account":{"login":1234567,"server":"Broker-DEMO"},"exit":true}
{"type":"close","id":"a1b2-7","position":77,"volume":"1","magic":7710001,"deviation":10,"comment":"a1b2-7","expires_ms":1763380806000,"account":{"login":1234567,"server":"Broker-DEMO"},"exit":true}
{"type":"halt","id":"a1b2-8","accounts":[{"login":1234567,"server":"Broker-DEMO"}]}
{"type":"resume","id":"a1b2-9"}
```

How each maps onto `order_send`, mirroring the request shapes of an existing
production MT5 connector:

| request | `action` | details |
| --- | --- | --- |
| `submit` market | `TRADE_ACTION_DEAL` | `ORDER_TYPE_BUY`/`SELL` at the ask/bid, `ORDER_FILLING_RETURN` |
| `submit` limit/stop | `TRADE_ACTION_PENDING` | `ORDER_TYPE_{BUY,SELL}_{LIMIT,STOP}`, `ORDER_TIME_DAY`, `ORDER_FILLING_RETURN` |
| `cancel` | `TRADE_ACTION_REMOVE` | the order ticket |
| `modify` | `TRADE_ACTION_MODIFY` | price, sl and tp together; the order's own time-in-force kept |
| `sltp` | `TRADE_ACTION_SLTP` | the position ticket; `null` clears a side |
| `close` | `TRADE_ACTION_DEAL` | opposite side, `position` = the ticket, volume clamped to what is open |

Stops and targets are always the terminal's native SL/TP. A `close` for a
position that is not open is refused by the bridge without calling
`order_send`: on a netting account that deal would open a new position.
Quantick asks for more than any position holds when it flattens a `positions`
line whose side, volume, price, stop or target it could not read.

**Every price is put on the tick grid before `order_send`.** Each positive
`price`, `sl` and `tp` of the built request is moved to the nearest multiple
of the symbol's `trade_tick_size`, then rounded to its `digits`: a stop
dragged on the chart arrives wherever the pointer was (`172140.82`), and B3
refuses an off-grid stop or target as `10016` "Invalid stops" — on WINZ26
(tick 5, digits 0) `172140.82` goes as `172140` and `172207.6` as `172210`.
An entry `price` goes to the nearest tick; a stop or a target whose side
the bridge can name (the submit's side, the position's or the order's type)
goes to the tick on its own side, away from the entry (a long's stop down
and target up, a short's the other way), so a level dragged next to the
market never lands on or past it. A positive protection never snaps to `0.0`.
`0.0` (no stop, no target) stays `0.0`. A symbol whose information or tick
size is unknown has its prices sent as they came: an exit never waits on
symbol information.

### Kill switch

The bridge holds a latch of its own, independent of quantick's UI: a
sentinel file whose path quantick passes at launch as `--halt-file` (with
`--magic` and `--deviation` for its closes); by default `kill-switch.halt`
beside `trading-lock.toml` (`[broker.metatrader] halt_file` overrides it).
The bridge checks the file every pass, and a `halt` request writes it, so a
halt survives a restart of either side. Only `resume` removes it.

A halt is for the accounts it names (`accounts`, kept in the file), and one
more `halt` adds to them. The file is `halted` and, on a second line, the
accounts; written by hand it may name them the same way:

    halted
    [{"login": 1234567, "server": "Broker-DEMO"}]

A file without an account refuses entries and closes nothing.

Update quantick first, or both together, never the bridge alone. A quantick
that names accounts says so in its `watch` (`halts_by_account`). With an older
one connected the bridge does as before: a file without an account closes on
the account logged in, and its `halt` closes on that account and, until it
disconnects, on any other logged in. On an account no halt is for, it is told
`"halted":false`, as its waiting exits would wait for a sweep.

While latched, on the bridge's own magic only and on every symbol, the bridge:

1. refuses every `submit`, a `modify` that moves an order's price, and a
   `modify` or `sltp` that moves a stop away from the price, removes it, or
   moves it on a side it cannot name (`retcode` `null`,
   `"code":"kill.halted"`); cancels, closes, tightened stops and edited
   targets still run, but no `close` beside one the bridge itself sent for that
   position and still waits for: together they would turn it. One being
   cancelled counts for up to 9 seconds more;
2. every second for as long as it is latched, and only while an account it
   is for is logged in, reads the whole account,
   cancels every own working order, and on a symbol with none left closes
   every own position at market. Its own closes still working are left
   alone, known by their ticket, by the position they name or by their
   comment. One is sent again only once it was listed, is gone for two reads in
   a row and the position remains, or after 6 seconds without being listed. That is
   3 seconds once a fill was seen and for a `close` quantick asked for. That wait
   doubles, up to 12 seconds, with each close in a row that is never listed while
   the position stays the same. On a netting account it is kept for the symbol, so a
   position turned by a late fill waits too; on a hedging account for each
   position. While a close is listed no other goes out beside it, also when its
   cancel is refused. A listed close may rest for 3 seconds, counted again from
   each fill. After that it is taken for stuck, as the rest of a part fill can
   be, and cancelled every second until it leaves the list. It may have been
   only slow: each next one for that position may rest twice as long, up to 48
   seconds, so a broker that needs longer than that never fills one. Once the
   position was seen closed it is 3 seconds again, and so it is for a bridge
   that starts. On a netting account closes listed for more than the position
   still holds, as when an entry filled late, are cancelled at once. Right
   before each close the position is read again: gone, it is skipped; smaller,
   the close is. A `close` quantick asked for, also just before the halt, is
   waited for in the same way.
   A close on its way is remembered across a `resume` and repeated halts, so
   the next halt waits for it too, but not to close a position opened since. A
   limit or stop order still listed 3 seconds after its cancel was taken holds
   the close no longer; it goes on being cancelled every second. A market order
   does, as it may be a close.
   A failed read is retried, never taken as flat. The account is read again
   before each send: if it is another one or cannot be read, nothing more is
   sent, and what is left waits for the next pass on the right account.

Orders and positions with another magic are never touched. `halt` is
answered `{"type":"reply","id":…,"retcode":null,"durable":true,"halted":true}`,
`durable` false when the file could not be written (the latch then ends
with the process). `resume` is answered `"halted":false`, or, refused,
`"halted":true` with the reason as `error`. Everything then stays as it was, and
quantick may ask again, with a new `id`. While latched it is refused:

- while an own order or position is open on the account logged in, on any
  symbol;
- until that account, and each other the halt names, was seen with none for 12
  seconds in a row: something sent before may still fill. The accounts are read
  from the file again, as another bridge may have added one. An account is
  looked at only while it is logged in, and what was seen is forgotten when the
  bridge restarts. An account named with a `trade_mode` is seen only while that
  mode is read;
- while the lists, the account or the halt file cannot be read;
- when the file cannot be removed.

#### A bridge that starts while halted

A bridge that is halted writes the time of each close, the sweep's or one asked
for, into a file right before it sends it, and takes it back if the terminal
refuses. While a close is listed it writes the time every second. The next
bridge on that account and magic reads it once, when it starts, however the one
before ended: quantick closed, killed or crashed, or the bridge itself killed.
If that time is less than 12 seconds ago, the close may still fill. Until 12
seconds after it the new bridge sends no close, and refuses a `close` as one
beside the sweep's, latched or not; working orders are cancelled at once.
Without such a time nothing waits.

The file is in `%LOCALAPPDATA%\Quantick\bridge`, one per account, server and
magic, which its name does not tell. If it cannot be used the bridge closes as
if it were alone. A second quantick started on the same account waits in the
same way for the first one's close; after that the two do not know of each other.

#### When quantick dies

Without a latch the bridge ends with quantick. Latched, and quantick gone
without ending it, it is left behind: it goes on with step 2, dials nobody and
takes no request. Its log lines are dropped; the terminal's history shows its
closes by their comment, `quantick kill switch`. It ends when:

- every account the halt names was seen with no own order or position for 12
  seconds;
- the halt file is gone, looked at before each send;
- the terminal has been closed for 30 seconds; it is never started again;
- a bridge with its quantick is there for the same account and magic, also one
  with another halt file.

Closing quantick normally still ends its bridge, latched or not.

Only one of the two may send, which system locks on the same file say. A bridge
with its quantick holds one for as long as it runs. One left behind sends
nothing once such a lock is held; if it hangs in the middle of a send, it is
ended after 12 seconds. If the file cannot be used, it ends.

### reply (bridge → quantick)

```json
{"type":"reply","id":"a1b2-2","retcode":10009,"comment":"Request executed","order":501,"deal":901,"volume":"2","price":"125000","cached":false}
{"type":"reply","id":"a1b2-3","retcode":10016,"comment":"Invalid stops","order":0,"deal":0,"volume":"0","price":"0","cached":false}
{"type":"reply","id":"a1b2-7","retcode":null,"error":"position 77 is not open: nothing to close","cached":false}
{"type":"reply","id":"a1b2-7","retcode":null,"error":"not executed: it is for 1234567 at Broker-DEMO, and 7 at Broker-DEMO is logged in","code":"account.other","logged_in":{"login":7,"server":"Broker-DEMO"},"cached":false}
```

`retcode` and `comment` are the terminal's, verbatim; quantick decides which
codes mean success (10008 placed, 10009 done, 10010 partial, 10025 no
changes), which are a sure refusal (the list is `REFUSED_RETCODES` in
`crates/broker-mt5/src/machine/exit.rs`), and that any other leaves the outcome
unknown. `retcode` `null` means the bridge refused before asking the terminal,
or `order_send` returned nothing (`error` starts with `order_send returned
nothing` and the `last_error` code); an `error` quantick does not know is an
unknown outcome too. `order` is the broker ticket quantick shows on the order from then on.

### Idempotency

The bridge remembers every reply by request id for as long as its process
lives (bounded, oldest forgotten first). A request whose id was already
answered gets the remembered reply again, `"cached":true`, and **never reaches
`order_send` a second time** — a refusal is remembered too, never retried
behind the trader's back. Quantick resends an unanswered request only to the
same `instance`, same id and same line plus `"replay_only":true`: it asks for
the remembered answer, never for an execution.

```json
{"type":"submit","id":"a1b2-2","symbol":"WINZ26","side":"buy","kind":"market","volume":"2","sl":"124800","tp":null,"magic":7710001,"deviation":10,"comment":"a1b2-2","expires_ms":1763380806000,"account":{"login":1234567,"server":"Broker-DEMO"},"replay_only":true}
{"type":"reply","id":"a1b2-2","retcode":null,"unknown":true,"error":"never received: not executed","cached":false}
```

A `replay_only` request whose id this process never answered was never
received, so it is not executed — a late fill could land after the trader
stood down — and the answer is `"unknown":true` (remembered like any other,
so the id can never execute later). Quantick reports that nothing was
sent. A bridge with a new instance has no memory, so quantick resends
nothing and treats those requests' outcome as unknown until the next `state`
shows it.

### state (bridge → quantick)

```json
{"type":"state","symbol":"WINZ26","account":{"login":1234567,"server":"Broker-DEMO","company":"Broker Ltd","trade_mode":"demo","margin_mode":"exchange","balance":"100000.00","currency":"BRL"},"positions":[{"ticket":77,"side":"buy","volume":"2","price_open":"125000","sl":"124800","tp":null,"magic":7710001,"time_msc":1000}],"orders":[],"deals":[],"closed_orders":[],"halted":false,"own_elsewhere":[{"symbol":"WDOZ26","net_volume":"-1","positions":1,"orders":0}]}
```

One line holds everything about the watched symbol, so quantick applies it as
one fact — deals before positions. Pushed when anything in it changes, after
every reply, and at least every two seconds.

- `account` — `null` when the terminal is logged out, could not list its
  positions or orders, or changed login before new deals were read. The lists
  beside it say nothing: quantick keeps showing what it read last, marked as
  such, and sends nothing. `trade_mode` is
  `demo`, `contest` or `real`, read from `account_info().trade_mode`.
  `margin_mode` is `netting`, `exchange` or `hedging`; quantick refuses a
  hedging account (the bridge reports it, it does not refuse it).
- `positions`, `orders` — everything on the symbol, **with its `magic`**:
  quantick treats any magic other than its own as another program's, shows it,
  never touches it, and refuses new entries while it exists. An order's `kind`
  is `market`, `limit`, `stop`, `stop_limit` or `close_by`.
- An empty `positions` proves nothing: a terminal that is connecting, just
  logged in or slow may answer so with a position open. Quantick cancels an
  exit left resting only once the `deals` took off all that was listed.
- A position's `identifier`, sent when it is not the `ticket`, is what its
  deals' `position_id` names: a fill that turns a position changes the ticket.
- An order and a deal carry their `comment`, the id of the request that placed
  them: how an order with no clear answer is found again. Optional: without it
  such an order is found by its ticket, or acknowledged by the trader.
- `deals` — trade deals on the symbol not yet pushed on this connection
  (`entry` `in`/`out`/`inout`/`out_by`; `reason` `client`, `expert`, `sl`,
  `tp`, ...). A new connection pushes the recent history again; quantick dedups
  by ticket. So does a `watch` of another symbol: after a log-in quantick
  watches `-`, a name no broker lists, and then its symbol again, and reads
  no state before the second answer. The first state of a login and symbol is
  history, not news; read again later in the run, only deals not seen by then
  are news. A deal the
  terminal writes late, stamped older than the newest one already pushed, is
  pushed when the bridge next reads the whole history window (every ten
  seconds), once.
- `halted` — the bridge's kill switch is latched: entries are refused on
  every account. `halted_on`, while latched, lists the accounts it is for.
- `own_elsewhere` — own-magic exposure on every symbol but the watched one,
  read from the whole account: `net_volume` (bought positive), open
  `positions` and working `orders`, per symbol. When the terminal could not
  list the account it is `[]` and `"own_elsewhere_unknown":true` is added.
- `lists_unread` — `true` when an account is logged in but its positions or
  orders could not be listed: `account` is then `null` and the lists are empty.
- `closed_orders` — orders that left the working list, once the terminal's
  history says how: `canceled`, `expired`, `rejected`, `partial`, `filled`,
  or `unknown` when no record of how it ended appeared in time (a record
  still `started` or `placed` is waited on, never reported). A filled order is
  answered by its deal.

Deal and position times are the server's wall clock as the terminal stores
them; quantick stamps fills with the venue time of the last print it saw
rather than converting them.
