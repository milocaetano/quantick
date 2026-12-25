#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! Every public wire type, sampled from its own published JSON Schema: the
//! schema accepts what the type reads, the type writes what the schema
//! accepts, and writing what was read back is a fixed point. A type that serde
//! only reads must read what its schema accepts.
//!
//! The lists in `common/catalog.rs` name each type once; a type added to the
//! wire joins its list.

mod common;

use common::Choices;
use common::catalog::{READ_ONLY, ROUND_TRIPS};
use proptest::prelude::*;

/// Run every check on one set of choices and name each type that fails.
fn failures(choices: &[u8]) -> Vec<String> {
    let mut failed = Vec::new();
    for (name, check) in ROUND_TRIPS.iter().chain(READ_ONLY) {
        let choices = Choices::new(choices.to_vec());
        let outcome = std::panic::catch_unwind(|| check(choices));
        if let Err(cause) = outcome {
            let said = cause
                .downcast_ref::<String>()
                .cloned()
                .or_else(|| cause.downcast_ref::<&str>().map(|said| (*said).to_owned()))
                .unwrap_or_default();
            failed.push(format!("{name}: {said}"));
        }
    }
    failed
}

#[test]
fn the_smallest_sample_of_every_wire_type_round_trips() {
    let failed = failures(&[]);
    assert!(
        failed.is_empty(),
        "{} failed:\n{}",
        failed.len(),
        failed.join("\n")
    );
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(64))]

    /// Whichever variants, optional fields and sizes the choices pick.
    #[test]
    fn any_sample_of_every_wire_type_round_trips(choices in prop::collection::vec(any::<u8>(), 0..400)) {
        let failed = failures(&choices);
        prop_assert!(failed.is_empty(), "{} failed:\n{}", failed.len(), failed.join("\n"));
    }
}
