use serde_json::{Value, json};

// Shared test-only inventory checks; the comparator remains in quantick-control.
#[path = "../../control/tests/support/published_schema.rs"]
mod published_schema;
use published_schema::{ReleasedSchemas, V0_1_0, assert_each_removal_fails};

/// Every application document `schemas/control` holds: the registered
/// documents and each call schema none of them carries, as generated now.
fn generated() -> Vec<(String, Value)> {
    super::schemas::folded_catalog().1
}

fn generated_schema<'a>(generated: &'a mut [(String, Value)], name: &str) -> &'a mut Value {
    &mut generated
        .iter_mut()
        .find(|(file, _)| file == name)
        .unwrap_or_else(|| panic!("{name} is generated"))
        .1
}

#[test]
fn published_app_schemas_remain_compatible() {
    for released in ReleasedSchemas::all() {
        released.check_generated("app", generated()).unwrap();
    }
}

#[test]
fn every_published_app_schema_is_required_in_generated_coverage() {
    for released in ReleasedSchemas::all() {
        assert_each_removal_fails(&released, "app", &generated());
    }
}

#[test]
fn published_app_required_field_narrowing_fails_even_after_snapshot_regeneration() {
    let released = ReleasedSchemas::load(&V0_1_0);
    let name = "observer-events-read-input-v1.schema.json";
    assert!(released.schema(name).get("required").is_none());
    let mut generated = generated();
    let next = generated_schema(&mut generated, name);
    assert!(next.get("required").is_none());
    next["required"] = json!(["limit"]);
    // A regenerated snapshot could now equal `next`; the released gate still
    // compares it to the schema v0.1.0 published.
    let error = released.check_generated("app", generated).unwrap_err();
    assert!(
        error.contains(name) && error.contains("`limit` became required"),
        "{error}"
    );
}

fn generated_intake_lag(generated: &mut [(String, Value)]) -> &mut Value {
    let name = "observer-health-summary-v1.schema.json";
    &mut generated_schema(generated, name)["$defs"]["TapeHealthSnapshot"]["properties"]["intake_lag"]
}

#[test]
fn the_generated_intake_lag_field_carries_the_retired_marker() {
    let mut generated = generated();
    let intake_lag = generated_intake_lag(&mut generated);
    assert_eq!(intake_lag["deprecated"], json!(true), "{intake_lag}");
    assert_eq!(intake_lag["x-retired"], json!(true), "{intake_lag}");
}

#[test]
fn removing_the_published_intake_lag_field_fails() {
    let released = ReleasedSchemas::load(&V0_1_0);
    let name = "observer-health-summary-v1.schema.json";
    let published = &released.schema(name)["$defs"]["TapeHealthSnapshot"]["properties"];
    assert!(published.get("intake_lag").is_some());
    let mut generated = generated();
    // The retired marker does not excuse the removal.
    assert_eq!(
        generated_intake_lag(&mut generated)["x-retired"],
        json!(true)
    );
    let tape = &mut generated_schema(&mut generated, name)["$defs"]["TapeHealthSnapshot"];
    let properties = tape["properties"].as_object_mut().unwrap();
    assert!(properties.remove("intake_lag").is_some());
    // Regenerating the snapshot after deleting the field would keep the
    // snapshot test green; the released gate still names the deletion.
    let error = released.check_generated("app", generated).unwrap_err();
    assert!(
        error.contains(name) && error.contains("/properties/intake_lag: property was removed"),
        "{error}"
    );
}
