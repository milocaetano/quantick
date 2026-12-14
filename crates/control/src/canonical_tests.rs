use serde_json::json;

use super::*;

#[test]
fn objects_are_sorted_and_utf8_is_not_escaped() {
    assert_eq!(
        canonical_json(&json!({"z": 1, "é": "naïve", "a": [2, 1]})).unwrap(),
        "{\"a\":[2,1],\"z\":1,\"é\":\"naïve\"}"
    );
}

#[test]
fn floating_point_numbers_are_rejected() {
    assert_eq!(
        canonical_json(&json!(1.5)),
        Err(CanonicalJsonError::FloatingPointNumber)
    );
}
