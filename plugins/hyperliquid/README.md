# quantick-plugin-hyperliquid

Hyperliquid perpetuals over public data, speaking the
[provider plugin protocol](../../docs/plugins/PROTOCOL.md). No account, no orders.

- Trades from the venue's `trades` channel, oldest first, with its aggressor side. A new
  connection opens with the venue's recent trades: repeats are dropped by `(time, tid)`, and a
  connection that does not reach back to a print already held, or an unreadable row, sends
  `tape_gap`.
- Book from `l2Book`: at most 20 levels a side, a snapshot then only what changed; `book_down`
  when the connection ends.
- Candles from `candleSnapshot`, two days a slice, newest first, one request at a time.
- The day's open from the venue's daily candle.
- Older trades: none, the venue pages no history.
- Symbol search over `meta`, read once a session. No price tick: the venue fixes none. Coins with
  a lower-case name (`kPEPE`) are left out, as this plugin could not open them.

quantick ships this folder beside its executable.
Not settable yet: the 30 s of trade silence that reconnects.

```powershell
cargo build --release --manifest-path plugins/hyperliquid/Cargo.toml
cargo test --manifest-path plugins/hyperliquid/Cargo.toml
```

To install, copy `plugin.toml` and the built `quantick-plugin-hyperliquid` into
`plugins/hyperliquid/` of quantick's data folder.
