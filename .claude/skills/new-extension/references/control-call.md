# Control call — one impl

Exemplar: `crates/control-handlers/src/strategy_desk.rs`; `workspace_book/calls.rs` when the host lends a port.

A call is its owner's input type plus one `impl Call` (`crate::call`) beside its handlers: a `CallSpec` and `run`.
Calls sharing an input are zero-sized markers naming it as `Call::Input`.

- `register` docks each with `dock_call`, which builds the descriptor from the spec and both types' schemas.
- `READBACKS`, `documents()` and UI rows sit beside them; the manifest row says `handler_catalog_readbacks`.
- UI rows join the matrix in `crates/control-handlers/src/wire/ui_behaviours.rs`.

Adding a call: the impl plus its `dock_call` line; regenerate the docs and `schemas/control`.
An `Optional` readback also needs its payload row in the retry proof its `proven_by` names.
A new wire type adds its `documents()` row.
