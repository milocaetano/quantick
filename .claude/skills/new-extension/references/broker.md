# Adding a broker

A broker is always an execution plugin, never another `BrokerVenue` in the core.

## Write

1. A program that speaks the [provider protocol](../../../../docs/plugins/PROTOCOL.md): its [execution extension](../../../../docs/plugins/EXECUTION.md) for orders, the market-data messages too if it feeds charts.
2. Its `plugin.toml`, `capabilities` naming what it does.
3. A test that implements `plugin-conformance`'s `Broker` over a fake broker and runs every scenario.

The user turns it on under `[broker.plugins.<id>]`: `enabled`, `symbols`.

## Traps

- Debug, test and `harness` builds start only the reference plugin, `fake-exec-plugin`.
- Only demo accounts that net their positions take entries. `treat_as_real` defaults to `true`, which blocks entries on a demo account too.
- Data and execution are separate processes of the same program: allow for two broker sessions.
- `login` is a number. A text account id goes in `server`.
- `order_amend` is specified, but the core never sends it.
