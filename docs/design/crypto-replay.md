# Replay for crypto assets: findings and plan

A plan, not a description of the code, and nothing here is scheduled
([issue 2895](https://github.com/milocaetano/quantick/issues/2895)). Code read
from `dev` at `9bac44a91`; provider facts checked on 2026-12-31. Delete this
file when the work it plans is done or dropped.

## Short answer

Playback already works for any provider. Only **getting the data** is tied to
MetaTrader. Binance publishes every aggregate trade for free, so Binance needs
no candle replay: download a day and play it tick by tick.

## What assumes MetaTrader

The player, the clock, the session file and the `replay.transport.set` /
`replay.library.list` calls are provider-neutral. The couplings:

| Where | Coupling | Change needed |
| --- | --- | --- |
| `crates/feed/src/replay_desk.rs:195,226` | One `source`, always built as `Mt5SessionSource`. | Pick the source by the chart's provider. |
| `crates/feed/src/replay_download.rs:41,315,347` | The only `SessionSource` launches `tools/mt5/export_session.py`; the port itself returns process command lines. | The download belongs to the provider's plugin. |
| `crates/feed/src/replay_download.rs:120-122,243-302` | The host parses the exporter's event codes and writes MetaTrader error texts. | The provider sends its own headline and fix. |
| `crates/feed/src/replay_download.rs:83`, `replay_desk.rs:38` | "Broker clock" offset in every request. | A provider setting; crypto is UTC. |
| `crates/ui-egui/src/replay_get_data.rs:62,246,340-407` | "MetaTrader 5" label, "broker" texts, clock picker. | Provider name and options from the source. |
| `crates/ui-egui/src/surfaces/replay_browser.rs:243,353` | Only MetaTrader symbols are offered; hover names MetaTrader 5. | Follows from the first row. |
| `crates/replay/src/download_selection.rs:27,31` | Fixed size estimate (49 bytes a print, 1,000,000 prints a day). | The source states its estimate. |
| `crates/replay/src/format.rs:79`, `library.rs:93` | Help text points to the MT5 importer example. | Reword. |
| `crates/replay/src/context.rs` | Run-up candles are called "broker candles" and carry no buy/sell split. | Name the source; the split can wait. |
| Session file format | No provider line, so a recording is matched to an asset by symbol alone. | Add `# source=`. |

Also: there is no named call for **Get data**, and no recorder for crypto live
tape. Deal recording (`crates/replay/src/recorder.rs`) is MetaTrader-only by
nature (`trades` bars need its deal counter) and needs no change. No feed
configuration is replay-specific.

## What each crypto provider offers

The configured crypto feeds are `binance`, `binance-futures` and `hyperliquid`
(`crates/ui-egui/config/feeds.toml`). The other providers are not crypto.

| | Binance spot | Binance USD-M perpetual | Hyperliquid perpetuals |
| --- | --- | --- | --- |
| Historical trades, free | Yes: [public archive][vision] | Yes: [public archive][vision] | No free archive. [S3 node fills][hl-hist], downloader pays transfer |
| Trades over the API | [`aggTrades`][spot-rest], 1,000 a page | [`aggTrades`][um-rest], **last 48 hours only** | Live stream only; [no history endpoint][hl-info] documented |
| BTC trades since | 2017-08 (monthly file exists) | 2020-01 (2019-12 is absent) | Not verified |
| Finest candle | 1 s | 1 m in the API; archive lists 1 s for spot and futures, not checked for futures | 1 m |
| Candle reach | Full archive | Full archive | [Latest 5,000 only][hl-info]: 1 m = 3.5 days, 5 m = 17 days, 1 h = 208 days |
| API limit | 6,000 weight a minute; `aggTrades` costs 4 | 2,400 a minute; `aggTrades` costs 20 | [Weighted per IP][hl-rate]; `candleSnapshot` 20 plus 1 per 60 candles |
| Order-book history | None in the documented archive | None in the documented archive | [L2 snapshots in S3][hl-hist], monthly, "may be missing" |
| Terms | [Non-commercial, plus personal trading][vision-terms] | Same | Not verified |

Measured for BTCUSDT on 2026-12-30:

| Daily archive file | Zip | CSV | Rows |
| --- | --- | --- | --- |
| Spot trades | 17 MB | 103 MB | 1.19 M |
| Perpetual trades | 24 MB | 131 MB | 1.98 M |
| Spot 1 s candles | 2.4 MB | 13 MB | 86,400 |
| Spot 1 m candles | 0.07 MB | 0.2 MB | 1,440 |

Archive facts that matter for the converter ([README][vision]): daily files
appear the next day; each zip has a `.CHECKSUM`; spot timestamps are
**microseconds** from 2025; futures files have a header row and spot files do
not; `is_buyer_maker = true` means the seller was the aggressor. The futures
`aggTrades` API leaves out insurance-fund and ADL trades ([docs][um-rest]).

**Terms.** The Binance datasets are CC BY-NC-SA 4.0 with an exception for
trading one's own funds. They forbid redistribution, third-party trading and
use inside commercial products. So quantick downloads to the user's machine
only, ships no data, and test fixtures must be made by hand, not cut from the
archive.

## Recommendation

| Provider | Tick replay | Bar replay |
| --- | --- | --- |
| Binance spot and perpetual | **Yes**, from the archive. Do this first. | Not needed. |
| Hyperliquid | **Record the live tape** from now on; buying history from S3 is a decision below. | **Fallback** for days not recorded, within the 5,000-candle reach. |

## Design

### Tick replay (Binance)

The Binance plugin lists and downloads days: fetch the zip, check the checksum,
stream it into the existing session CSV (`Date,Time,Price,Volume,Side`, UTC,
milliseconds, `# side_source=exchange`), and write the run-up as 1 m candles in
the existing context file. Nothing downstream changes. The live feed also reads
aggregate trades, so replayed tick and volume bars follow the same rule.

Download the zip to a temporary file and delete it after conversion; skip days
already on disk. A converted day is an estimated 55 MB (spot) to 95 MB
(perpetual), so a month is 2-3 GB; show the size before downloading and never
delete a session on our own. A session is loaded whole into memory today; a
2 M-print day, doubled by "join the day before", must be measured.

### Bar replay (fallback)

- **Data:** one candle file per day, downloaded by the plugin and cached like a
  session. No trades are made from it.
- **Channel:** a new `FeedEvent` carrying one closed candle, appended to the
  venue-candle series that time panes already draw. The engine's trade path is
  not touched.
- **Inside a candle:** nothing moves. The candle appears whole when the replay
  clock reaches its close. An open-high-low-close animation would invent a path.
- **Controls:** the same bar. Step shows the next candle; speed is market time
  (1x = one minute per 1 m candle); jump sends `Reset` and rebuilds.
- **Capabilities:** a new `trade_tape = false`; `book_capture`,
  `history_paging`, `deal_counter` and `order_routing` false; `ohlcv_history`
  true. The UI gates on these, never on "is it a replay?".
- **Unavailable, and said so in place** ("this source has candles only"):
  footprint, bubbles, big trades, tick/volume/dollar/imbalance/`trades` bars,
  depth heatmap, volume profile, and anything else computed from prints. Delta
  only if the candle carries the venue's split (Binance does; Hyperliquid's
  does not, per the current plugin). The transport bar reads `1 m candles`.
- **Indicators, alerts, strategies:** see a candle only at its close. Each one
  needs checking; those that read prints stay off.

### Simulated orders on candles

The path inside a candle is unknown, so the rule must assume the worse case:

- An order placed after candle N closes can fill from candle N+1.
- Market: at N+1's open.
- Limit: only if the candle trades **through** the price, at the limit.
- Stop: if touched, at the stop, or at the open when it gaps past.
- Stop and target in one candle: the stop wins.
- Entry filled inside a candle: only its stop may fill in that same candle.

Every such trade is journaled as "filled from candles" and kept apart in the
report. The first version can ship with orders off.

## Plan

Sizes are production lines, estimates. Steps 1-5 deliver Binance tick replay.

| # | Step | Size | Risk |
| --- | --- | --- | --- |
| 1 | Neutral download port: source chosen by provider, no MetaTrader text in host or UI, `# source=` line | ~250 | Low |
| 2 | Plugin protocol: list days, download a day, progress, cancel; a capability flag | ~400 | Medium: public contract |
| 3 | Binance plugin implements it from the archive (needs a zip reader) | ~400 | Medium: parsing |
| 4 | Named call for Get data | ~200 | Low |
| 5 | Measure a 2 M and 4 M print session; stream the load if too slow or large | ~0-200 | Medium |
| 6 | Move the MetaTrader exporter behind the same door | ~300 | Medium-high: a flow in daily use |
| 7 | Record a plugin's live tape as session files (Hyperliquid), gaps labelled | ~300 | Medium |
| 8 | Bar replay core: candle file, clock over candles, event, capability | ~600, two PRs | High: feeds every consumer |
| 9 | Bar replay screens: gates, reasons, labels | ~300 | Medium |
| 10 | Simulator fills from candles | ~350 | High: orders and money |

## Open decisions for the trader

1. Are the Binance terms acceptable? Fine for personal trading; not if quantick
   is ever sold or shares data.
2. Spot, perpetual, or both first?
3. Hyperliquid tick history: open an AWS account and pay transfer, only record
   from now on, or neither? (Suggested: record.)
4. Is bar replay still wanted once Binance has ticks? It mainly serves
   Hyperliquid's unrecorded days.
5. If so: orders off, or the pessimistic rule above?
6. Keep every downloaded day, or ask to clean up above a disk limit?
   (Suggested: keep, show the size.)

## Not verified

- Hyperliquid's terms of use (the page did not render).
- Hyperliquid S3: first date, file sizes, cost, completeness.
- The first date of each Binance symbol other than BTCUSDT.
- How far back spot REST `aggTrades` goes: one request from id 0 returned a
  trade of 2025-01-01, which the docs do not explain. The plan uses the archive.
- Load time and memory of a crypto day in quantick: not run.

## Proposed follow-up issues (none filed)

1. `refactor(replay): choose the download source by provider` (step 1)
2. `feat(plugins): session download in the provider protocol` (step 2)
3. `feat(binance): download days for tick replay` (steps 3, 5)
4. `feat(control): download a replay day by a named call` (step 4)
5. `refactor(metatrader): serve replay downloads from the plugin` (step 6)
6. `feat(replay): record a plugin's live tape` (step 7)
7. `feat(replay): candle replay` (steps 8-10, after decisions 4 and 5)

[vision]: https://github.com/binance/binance-public-data
[vision-terms]: https://github.com/binance/binance-public-data/blob/master/TERMS_AND_CONDITIONS.md
[spot-rest]: https://developers.binance.com/docs/binance-spot-api-docs/rest-api/market-data-endpoints
[um-rest]: https://developers.binance.com/docs/derivatives/usds-margined-futures/market-data/rest-api/Compressed-Aggregate-Trades-List
[hl-hist]: https://hyperliquid.gitbook.io/hyperliquid-docs/historical-data
[hl-info]: https://hyperliquid.gitbook.io/hyperliquid-docs/for-developers/api/info-endpoint
[hl-rate]: https://hyperliquid.gitbook.io/hyperliquid-docs/for-developers/api/rate-limits-and-user-limits
