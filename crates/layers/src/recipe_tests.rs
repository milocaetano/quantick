use super::*;

#[test]
fn clean_recipe_defaults_only_switches_it_can_capture() {
    let registered = [ChartLayer::Footprint, ChartLayer::Bubbles];
    let empty = BTreeMap::new();
    assert_eq!(
        recipe_states(&registered, &empty, true),
        BTreeMap::from([(ChartLayer::Footprint, ChartLayer::Footprint.0.default_on)])
    );
    assert!(recipe_states(&registered, &empty, false).is_empty());
    let explicit = BTreeMap::from([(ChartLayer::Bubbles.id().to_owned(), true)]);
    assert_eq!(
        recipe_states(&registered, &explicit, true).get(&ChartLayer::Bubbles),
        Some(&true)
    );
}
