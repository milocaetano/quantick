//! Declarative wire-side capability boilerplate helper.
//!
//! Keeps one capability's wire contract — identifier constant, input/result
//! structs (`deny_unknown_fields` on input, `JsonSchema` on both), `Spec`,
//! `documents()`, and `READBACKS` where the retry matrix requires rows — in a
//! single block. Attributes written on
//! a struct or a field pass through, so doc comments still become schema
//! descriptions; they follow the derives, so `#[serde]`, `#[schemars]` and an
//! extra `#[derive]` all apply.
//!
//! Each block also emits the wire tests of the structs it declares, in a test
//! module named after the `Spec`: the serde round trip against the type's own
//! schema, and how that schema may grow. No list names these types, so the
//! macro is for this crate only.
//!
//! # Complete example
//!
//! ```ignore
//! crate::define_capability! {
//!     pub const EXAMPLE_ID: &str = "example.toggle.set";
//!     input: /// Toggle the example.
//!     struct ExampleInput { pub tab_id: WireU64, pub enabled: bool },
//!     result: #[derive(Eq)] struct ExampleResult { pub tab_id: WireU64, pub changed: bool },
//!     spec: EXAMPLE = {
//!         module: MODULE_ID,
//!         title: "Toggle example",
//!         description: "Switches the example setting on one tab.",
//!         permissions: LAYOUT_PERMISSIONS,
//!         stale_input_safety: Some("Repeating the same value is a no-op."),
//!         posture: DURABLE,
//!     },
//!     // Only where `retry_matrix::needs_row` asks for it.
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
//! Pair in `quantick-control-handlers` with one `impl Call` docked by
//! `crate::call::dock_call`, and a plain `pub const BEHAVIOURS: &[UiBehaviour]`
//! slice when backed by a UI control.
//!
//! # Wire-only form
//!
//! Led by `call;`, a block emits the identifier, the `Spec` and whichever of
//! the two structs it names — no `READBACKS`, no `documents()` — for a
//! `Call` impl (`dock_call`) to reference. Several such blocks may share one
//! module, and a call whose input or result another block defines leaves that
//! struct out; the family keeps its own readbacks and documents.
//!
//! ```ignore
//! crate::define_capability! {
//!     call;
//!     pub const EXAMPLE_UNDO_ID: &str = "example.toggle.undo";
//!     result: struct ExampleUndoResult { pub changed: bool },
//!     spec: EXAMPLE_UNDO = { /* as above */ },
//! }
//! ```

/// Define one capability's wire identifier, input/result structs, `Spec`,
/// `documents()` and any `READBACKS` from a single spec block; led by `call;`,
/// only the identifier, the structs it names and the `Spec`.
#[macro_export]
macro_rules! define_capability {
    (
        call;
        pub const $id_const:ident: &str = $id_str:expr;
        $(input: $(#[$in_meta:meta])* struct $input:ident {
            $( $(#[$in_attr:meta])* pub $in_field:ident: $in_ty:ty ),* $(,)?
        },)?
        $(result: $(#[$out_meta:meta])* struct $result:ident {
            $( $(#[$out_attr:meta])* pub $out_field:ident: $out_ty:ty ),* $(,)?
        },)?
        spec: $spec_const:ident = {
            module: $module:expr,
            title: $title:expr,
            description: $description:expr,
            permissions: $permissions:expr,
            stale_input_safety: $stale_input_safety:expr,
            posture: $posture:expr $(,)?
        } $(,)?
    ) => {
        pub const $id_const: &str = $id_str;

        $(
            #[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize, schemars::JsonSchema)]
            #[serde(deny_unknown_fields)]
            $(#[$in_meta])*
            pub struct $input {
                $( $(#[$in_attr])* pub $in_field: $in_ty, )*
            }
        )?

        $(
            #[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize, schemars::JsonSchema)]
            $(#[$out_meta])*
            pub struct $result {
                $( $(#[$out_attr])* pub $out_field: $out_ty, )*
            }
        )?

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

        #[cfg(test)]
        #[allow(non_snake_case, clippy::items_after_test_module)]
        pub(crate) mod $spec_const {
            $(
                #[test]
                pub(crate) fn input() {
                    $crate::wire_checks::declared::<super::$input>();
                }
            )?
            $(
                #[test]
                pub(crate) fn result() {
                    $crate::wire_checks::declared::<super::$result>();
                }
            )?
        }
    };
    (
        pub const $id_const:ident: &str = $id_str:expr;
        input: $(#[$in_meta:meta])* struct $input:ident { $($in_body:tt)* },
        result: $(#[$out_meta:meta])* struct $result:ident { $($out_body:tt)* },
        spec: $spec_const:ident = { $($spec:tt)* },
        $(readbacks: $rows:tt,)?
        documents: [ $( ($doc_file:expr, $doc_ty:ty) ),* $(,)? ] $(,)?
    ) => {
        $crate::define_capability! {
            call;
            pub const $id_const: &str = $id_str;
            input: $(#[$in_meta])* struct $input { $($in_body)* },
            result: $(#[$out_meta])* struct $result { $($out_body)* },
            spec: $spec_const = { $($spec)* },
        }

        $(pub const READBACKS: &[$crate::readback::Readback] = &$rows;)?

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
