use serde_json::Value;

// Shared test-only inventory checks; the comparator remains in quantick-control.
#[path = "../../../../control/tests/support/published_schema.rs"]
mod published_schema;
use published_schema::{ReleasedSchemas, assert_each_removal_fails};

fn generated() -> Vec<(String, Value)> {
    crate::control::schema_catalog::documents()
        .into_iter()
        .map(|document| (document.file_name.to_owned(), document.schema))
        .collect()
}

#[test]
fn published_observer_schemas_remain_compatible() {
    ReleasedSchemas::load()
        .check_generated("app", generated())
        .unwrap();
}

#[test]
fn every_published_observer_schema_is_required_in_generated_coverage() {
    assert_each_removal_fails(&ReleasedSchemas::load(), "app", &generated());
}
