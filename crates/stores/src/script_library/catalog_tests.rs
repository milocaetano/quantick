use super::*;

#[test]
fn every_popular_indicator_is_a_distinct_embedded_script() {
    let mut ids = std::collections::BTreeSet::new();
    for metadata in POPULAR_INDICATORS {
        assert!(ids.insert(metadata.id), "duplicate {}", metadata.id);
        assert!(EMBEDDED_SCRIPTS.iter().any(|(id, _)| *id == metadata.id));
        assert!(!metadata.description.is_empty());
        assert_eq!(script_title(metadata.id), metadata.title);
    }
    let mut embedded = std::collections::BTreeSet::new();
    for (id, _) in EMBEDDED_SCRIPTS {
        assert!(embedded.insert(*id), "duplicate embedded {id}");
    }
    assert_eq!(script_title("my-indicator.pine"), "my indicator");
}
