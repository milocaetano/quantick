# MetaTrader 5 Provider Plugin (`metatrader5`)

Market data from the local tick bridge, as a [provider plugin](../../docs/plugins/PROTOCOL.md).
It sends no order. It is off until turned on, and does not ship: the built-in
MetaTrader feed is unchanged.

## Use

1. `cargo build --release --manifest-path plugins/metatrader/Cargo.toml`
2. Put `plugin.toml` and `quantick-plugin-metatrader` in a folder of quantick's plugins, and turn it on.
3. Start a bridge for each symbol, on that symbol's port:
   `python plugins/metatrader/bridge/quantick_bridge.py --symbol WIN$N --port 9100`
   (or the Expert Advisor with `InpPort`).

The built-in feed listens on port 9100 too: use another port while both are in use.

Settings: the listen address (loopback only), `SYMBOL=PORT` entries (one port
carries one symbol), and the aggressor side (`tick_rule` or `flags`).

## What it serves

Live trades, the side of each print, the order book, the deal counter, candles
the bridge pushed, *load older*, gaps and reconnects. It runs the built-in
feed's own listener and decoder (`crates/feed-mt5`), linked.

## What the built-in feed does and this does not

- A reconnect refills what was missed as recovered prints (no order, strategy
  or alarm reacts to them); what the bridge's history no longer reaches is
  marked as a gap.
- The session's opening slices are not drawn on their own: *load older* shows them.
- The bridge is not started for you.
- No settlement reference (day change), no latency split, no day download for replay.
- Prices show the decimals of the book's tick size, none stated without a book.
- No symbol search: the tick bridge lists none.

`quantick_plugin_mt5.py` is deleted by the PR that gives this plugin symbol search and candle reads on demand.

## The bridges

[`bridge/`](bridge/README.md) holds the MetaTrader 5 expert advisor and the Python bridges quantick starts today; [`tools/`](tools) the session exporter and tick recorder. A package holds only these two folders, with no `plugin.toml`.

## The Python draft

`quantick_plugin_mt5.py` reads the terminal itself and is no longer what
`plugin.toml` starts. It stays until this plugin covers its symbol search and
its candle reads on demand.

## Running Tests

`cargo test --manifest-path plugins/metatrader/Cargo.toml` drives the plugin with a fake bridge.

The draft's test suite uses a deterministic in-memory `FakeMt5Backend` and runs without MetaTrader 5 installed:

```bash
python -m unittest discover -s plugins/metatrader/tests -v
```
