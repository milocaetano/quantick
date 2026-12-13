use super::*;

#[test]
fn anchor_uses_earliest_timestamp_then_source_order_and_retains_only_supported_dates() {
    let mut anchors = RecordedOpeningAnchors::default();
    anchors.observe(1070, 0);
    anchors.observe(1010, 8);
    anchors.observe(1010, 3);
    anchors.observe(1011, 1);
    assert_eq!(anchors.ordinals().collect::<Vec<_>>(), [3]);
    for day in 1..=8 {
        anchors.observe(day * UTC_DAY_MS + 1000, day as usize + 10);
    }
    assert_eq!(
        anchors.ordinals().collect::<Vec<_>>(),
        (11..=18).collect::<Vec<_>>()
    );
    anchors.observe(500, 30);
    assert_eq!(anchors.ordinals().count(), 8);
}
