# quantick-plugin-kit

A library, not a plugin: the code the Binance and Hyperliquid plugins share, linked by path.

- `backoff`: the delays between reconnects, the silence and connect limits.
- `connect`: one bounded websocket connection attempt.
- `plan`: how a candle span is cut into slices, newest first.
- `candles`: one candle request and the frames that answer it.

It links `quantick-plugin-protocol` and no other quantick crate, so a plugin outside
quantick's repository can use it too.
