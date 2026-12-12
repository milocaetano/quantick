# Control call — one impl

Exemplar: `crates/control-handlers/src/strategy_desk.rs`; `workspace_book/calls.rs` when the host lends a port.

A call is its owner's input type plus one `impl Call` (`crate::call`) beside its handlers: a `CallSpec`, whose `Spec` names a `Posture` const, and `run`.
Calls sharing an input are zero-sized markers naming it as `Call::Input`.

- `register` docks each with `dock_call`, adding both types' schemas.
- `READBACKS` and `BEHAVIOURS` (UI rows) sit beside them; the manifest row's `ui: BEHAVIOURS` joins the rows into the matrix.

Adding a call: the impl plus its `dock_call` line; regenerate the docs and `schemas/control`.
The fold names a call's schemas; `documents()` lists only a shared schema, legacy name or snapshot scope (`strategy_desk`: shared ones).
An `Optional` readback also needs its payload row in the retry proof its `proven_by` names.
