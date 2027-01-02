# MetaTrader 5 Provider Plugin (`metatrader5`)

Market data from the local tick bridge, as a [provider plugin](../../docs/plugins/PROTOCOL.md).
It sends no order. It is off until turned on, and does not ship: the built-in
MetaTrader feed is unchanged.

## Use

1. `cargo build --release --manifest-path plugins/metatrader/Cargo.toml`
2. Put `plugin.toml`, `quantick-plugin-metatrader` and the `bridge` and `tools` folders in a folder of quantick's plugins, and turn it on.
3. Install Python and the `MetaTrader5` package. The plugin starts a bridge for each subscribed symbol; the Expert Advisor with `InpPort` on that port works instead.

The built-in feed listens on port 9100 too: use another port while both are in use.

Settings: the listen address (loopback only), `SYMBOL=PORT` entries (one port
carries one symbol), the aggressor side (`tick_rule` or `flags`), starting the
tick bridge (a switch) and the Python interpreter (not a batch file).

## What it serves

Live trades, the side of each print, the order book, candles,
*load older*, gaps, reconnects and the day's change from the settlement. It runs the built-in feed's own listener and
decoder (`crates/feed-mt5`), linked.

Symbol search and candles are read from the terminal on demand, also with the
tick bridge off, and neither opens a closed terminal. A search asks every
running terminal, with no tab of the plugin open. When the terminal cannot be
read, candles are the ones the bridge pushed, marked incomplete.

## The bridge it starts

As the built-in feed: a bridge that dials in within three seconds is left alone
and one that ends is started again. After five runs in a row that did not stay
connected for a minute, a notice says so once and it is tried once a minute. It
ends with the subscription and with the plugin, killed or not. None is started
on a port the plugin could not open.

*Days to replay* are the built-in download itself, `tools/export_session.py`:
the same files, and the same question for the broker's clock when it cannot be
measured. It reads the clock the plugin's bridge measured, runs `python` (the
interpreter setting does not reach a download) and needs no bridge.

## What the built-in feed does and this does not

- A reconnect refills what was missed as recovered prints (no order, strategy
  or alarm reacts to them); what the bridge's history no longer reaches is
  marked as a gap.
- The session's opening slices are not drawn on their own: *load older* shows them.
- No latency split.
- The day's change is not withdrawn: after a new bridge session that reads no
  settlement, the last session's reference stays over its own span.
- A tab that opens after the next session's settlement was read is told only
  that one, so it shows no change for the session just closed.
- Prices show the decimals of the book's tick size, none stated without a book.

## The bridges

[`bridge/`](bridge/README.md) holds the MetaTrader 5 expert advisor and the Python bridges quantick starts today; [`tools/`](tools) the session exporter and tick recorder. A package holds only these two folders, with no `plugin.toml`.

## Running Tests

`cargo test --manifest-path plugins/metatrader/Cargo.toml` drives the plugin with fake bridges; `python` must be on the path.
