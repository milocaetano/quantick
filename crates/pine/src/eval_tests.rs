use super::*;

#[test]
fn value_stays_small() {
    assert!(
        std::mem::size_of::<Value>() <= 16,
        "Value is {} bytes; the per-bar path copies it",
        std::mem::size_of::<Value>()
    );
}
