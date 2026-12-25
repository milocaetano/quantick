#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! Contract section 4: a request schema that gains a variant is additive, and
//! a result schema that gains one is not. Every listed wire type's own schema
//! is grown by one string variant and compared both ways.

#[path = "common/catalog.rs"]
mod catalog;
mod common;

#[test]
fn a_gained_variant_is_additive_in_a_request_and_breaking_in_a_result() {
    let grown = catalog::types()
        .filter(|entry| common::gained_variant(entry.name, &(entry.schema)()))
        .count();
    assert!(grown > 10, "only {grown} wire schemas hold a string enum");
}
