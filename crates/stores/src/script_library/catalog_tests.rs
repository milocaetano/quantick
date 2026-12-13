use super::*;

#[test]
fn popular_catalog_has_exactly_twenty_two_distinct_embedded_scripts() {
    assert_eq!(POPULAR_INDICATORS.len(), 22);
    let mut ids = std::collections::BTreeSet::new();
    for metadata in POPULAR_INDICATORS {
        assert!(ids.insert(metadata.id), "duplicate {}", metadata.id);
        assert!(EMBEDDED_SCRIPTS.iter().any(|(id, _)| *id == metadata.id));
        assert!(!metadata.description.is_empty());
        assert_eq!(script_title(metadata.id), metadata.title);
    }
    assert_eq!(
        EMBEDDED_SCRIPTS.len(),
        31,
        "nine originals, renko_poc_flip and 21 market assets"
    );
    assert_eq!(script_title("my-indicator.pine"), "my indicator");
}
