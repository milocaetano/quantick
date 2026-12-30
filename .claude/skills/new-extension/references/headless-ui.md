# Headless UI surface: model, view, one catalog line

The route for a new UI surface with its own state or decisions.
Zero `QuantickApp` edits.

1. **Model** — `crates/ui-model/src/<name>.rs`: implement `quantick_ui_model::Model` with `State`, `Intent`, `Effects` and `update(&mut State, Intent) -> Effects`.
   Time arrives inside an intent; no egui, eframe or clock.
   Domain rules stay in their domain crate.
   Test `update` here when it decides something in a [critical area](../../implement/references/execute.md).
2. **View** — `crates/ui-egui/src/surfaces/<name>.rs`: implement `View<Model>`; `paint` borrows the cached state and returns at most one intent.
   Add the `effects` function that converts `Effects` into `SurfaceResponse`.
3. **Catalog** — one entry in `crates/ui-model/src/catalog.rs` naming the model module, the view module, the effect conversion, the frame `Slot` and whether effects stay `Local` or route to the `Host`.
   The catalog generates the module declarations, storage, intent/effect variants and slot drawing.

Every row ships. Tests of the registry itself use the test-only list in `crates/ui-egui/src/surfaces/tests/probe_catalog.rs`.

`toast` (`crates/ui-model/src/toast.rs`, `crates/ui-egui/src/surfaces/toast.rs`) is the shipped example.
