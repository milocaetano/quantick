# quantick-plugin-binance

Binance Spot and USD-M perpetuals over public data, speaking the
[provider plugin protocol](../../docs/plugins/PROTOCOL.md). No account, no orders.
One program serves two feeds, `binance` and `binance-futures`; a symbol ending in
`.p` is a perpetual.

- Trades: recent history from REST `aggTrades` while the `aggTrade` stream starts, the
  hole between the two read by id. Repeats are dropped; missing ids send `tape_gap`.
- Older trades: paged by aggregate id. USD-M retains 48 hours.
- Book: REST snapshot and `depth@100ms` updates, checked by update id. A book out of
  sequence is dropped (`book_down`) and rebuilt. `QUANTICK_BOOK_DEPTH` sets the levels.
- Candles from `klines`, with the venue's buy and sell split, two days a slice, newest
  first, one request at a time per symbol.
- The day's open and the price tick.
- Symbol search over `exchangeInfo`, spot and perpetual, read once a session, with each market's
  price tick.
- A host that answers 429 or 418 is left alone for as long as it asks.

Not settable yet: the 30 s of trade silence that reconnects.

```powershell
cargo build --release --manifest-path plugins/binance/Cargo.toml
cargo test --manifest-path plugins/binance/Cargo.toml
```

To install, copy `plugin.toml` and the built `quantick-plugin-binance` into
`plugins/binance/` of quantick's data folder.
