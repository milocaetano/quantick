# quantick-plugin-kit

A library, not a plugin: what data plugins share, linked by path. It links
`quantick-plugin-protocol` and no other quantick crate.

A new broker:

1. `plugin.toml`, and `hello` saying the same capabilities.
2. `main`: `cli::init_logging`, `cli::session`, `cli::exit`.
3. A type implementing `session::Plugin`, run by `session::serve`.
4. The venue's wire format, connections and pages.

[`plugins/hyperliquid`](../hyperliquid) is the example.

Also here: `candles` and `plan` (history slices), `day` (the day's open), `list`,
`backoff` and `connect`.
