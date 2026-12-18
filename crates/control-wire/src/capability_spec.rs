//! Declarative wire-side capability boilerplate helper.
//!
//! Keeps one capability's wire contract — identifier constant, input/result
//! structs (`deny_unknown_fields` on input, `JsonSchema` on both), `Spec`,
//! `READBACKS`, and `documents()` — in a single block.
//!
//! # Complete example
//!
//! ```ignore
//! crate::define_capability! {
//!     pub const EXAMPLE_ID: &str = "example.toggle.set";
//!     input: struct ExampleInput { pub tab_id: WireU64, pub enabled: bool },
//!     result: struct ExampleResult { pub tab_id: WireU64, pub enabled: bool, pub changed: bool },
//!     spec: EXAMPLE = {
//!         module: MODULE_ID,
//!         title: "Toggle example",
//!         description: "Switches the example setting on one tab.",
//!         permissions: LAYOUT_PERMISSIONS,
//!         stale_input_safety: Some("Repeating the same value is a no-op."),
//!         posture: DURABLE,
//!     },
//!     readbacks: [crate::readback::snapshot(
//!         EXAMPLE_ID, IdempotencyPolicy::Optional, SCOPE_ID, "tabs[].example",
//!         "the tab reports the requested value", &[crate::readback::EVERY_OPTIONAL_TEST],
//!     ).replays_stateful()],
//!     documents: [
//!         ("example-toggle-input-v1.schema.json", ExampleInput),
//!         ("example-toggle-result-v1.schema.json", ExampleResult),
//!     ],
//! }
//! ```
//!
//! Pair in `quantick-control-handlers` with `crate::call::{register_typed,
//! register_typed_outside_replay, run_typed, run_addressed_pane}` and a plain
//! `pub const BEHAVIOURS: &[UiBehaviour]` slice when backed by a UI control.

/// Define one capability's wire identifier, input/result structs, `Spec`,
/// `READBACKS`, and `documents()` from a single spec block.
#[macro_export]
macro_rules! define_capability {
    (
        pub const $id_const:ident: &str = $id_str:expr;
        input: struct $input:ident {
            $( $(#[$in_attr:meta])* pub $in_field:ident: $in_ty:ty ),* $(,)?
        },
        result: struct $result:ident {
            $( $(#[$out_attr:meta])* pub $out_field:ident: $out_ty:ty ),* $(,)?
        },
        spec: $spec_const:ident = {
            module: $module:expr,
            title: $title:expr,
            description: $description:expr,
            permissions: $permissions:expr,
            stale_input_safety: $stale_input_safety:expr,
            posture: $posture:expr $(,)?
        },
        readbacks: [ $($readback:expr),* $(,)? ],
        documents: [ $( ($doc_file:expr, $doc_ty:ty) ),* $(,)? ] $(,)?
    ) => {
        pub const $id_const: &str = $id_str;

        #[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize, schemars::JsonSchema)]
        #[serde(deny_unknown_fields)]
        pub struct $input {
            $( $(#[$in_attr])* pub $in_field: $in_ty, )*
        }

        #[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize, schemars::JsonSchema)]
        pub struct $result {
            $( $(#[$out_attr])* pub $out_field: $out_ty, )*
        }

        pub const $spec_const: quantick_control_host::authority::Spec =
            quantick_control_host::authority::Spec {
                id: $id_const,
                module: $module,
                title: $title,
                description: $description,
                permissions: $permissions,
                stale_input_safety: $stale_input_safety,
                posture: $posture,
                pagination: None,
            };

        pub const READBACKS: &[$crate::readback::Readback] = &[$($readback),*];

        /// Published schemas for this capability.
        pub fn documents() -> Vec<(&'static str, serde_json::Value)> {
            vec![$(
                ($doc_file, quantick_control::schema::generated_schema::<$doc_ty>()),
            )*]
        }
    };
}

#[cfg(test)]
#[path = "capability_spec_tests.rs"]
mod capability_spec_tests;
