# Control call — one impl

Exemplar: `crates/control-handlers/src/strategy_desk.rs`; `workspace_book/calls.rs` when the host lends a port.

A call is its owner's input type plus one `impl Call` (`crate::call`) beside its handlers: a `CallSpec`, whose `Spec` names a `Posture` const, and `run`.
Calls sharing an input are zero-sized markers naming it as `Call::Input`.

- `register` docks each with `dock_call`, adding both types' schemas.
- `READBACKS` sit beside them, only where `retry_matrix::needs_row` asks (money, protection, access). `BEHAVIOURS` (UI rows) only for a hotkey, menu row, tool or button, an act of several calls, or an exclusion; the manifest row's `ui: BEHAVIOURS` joins them into the matrix.

Adding a call on an existing owner: the wire block, the impl, its `dock_call` line and any readback it owes; nothing generated is committed.
The fold names a call's schemas; `documents()` lists only a shared schema, legacy name or snapshot scope (`strategy_desk`: shared ones).
An `Optional` readback also needs its payload row in the retry proof its `proven_by` names.
