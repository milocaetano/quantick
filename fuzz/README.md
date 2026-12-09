# Fuzz Targets

This excluded `cargo-fuzz` package exercises Quantick's untrusted-input parsers and feed decoders with `libfuzzer-sys`.

## Targets

- `pine_parse` — lexes, parses, compiles, and validates arbitrary UTF-8 strings via `quantick-pine`.
- `feed_binance_decode` — decodes Binance aggTrade WS/REST JSON, klines, and L2 depth snapshot/update payloads via `quantick-feed-binance`.
- `feed_hyperliquid_decode` — decodes Hyperliquid trade WS/REST JSON, L2 book images, and candle replies via `quantick-feed-hyperliquid`.
- `feed_mt5_decode` — decodes MT5 bridge NDJSON frames and stderr report lines, and runs tick, book, and rate mappers via `quantick-feed-mt5`.

## Running

`cargo-fuzz` requires a nightly Rust toolchain (for `-Zsanitizer=address`) and a `libFuzzer`-supported host (Linux or macOS; Windows builds require LLVM/Clang toolchains).

```sh
cargo install cargo-fuzz
cargo +nightly fuzz run pine_parse
cargo +nightly fuzz run feed_binance_decode
cargo +nightly fuzz run feed_hyperliquid_decode
cargo +nightly fuzz run feed_mt5_decode
```

To type-check the targets without running libFuzzer:

```sh
cargo check --manifest-path fuzz/Cargo.toml
```
