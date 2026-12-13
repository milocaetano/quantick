use super::*;

#[test]
fn target_changes_preserve_only_compatible_operators() {
    assert_eq!(
        for_target(Operator::Crossing, TargetKind::Channel),
        Operator::Entering
    );
    assert_eq!(
        for_target(Operator::Crossing, TargetKind::Rectangle),
        Operator::GreaterThan
    );
    assert_eq!(
        for_target(Operator::Inside, TargetKind::Value),
        Operator::Crossing
    );
    assert_eq!(
        for_target(Operator::LessThan, TargetKind::Rectangle),
        Operator::LessThan
    );
    for kind in [
        TargetKind::Value,
        TargetKind::Line,
        TargetKind::Channel,
        TargetKind::Rectangle,
    ] {
        for item in OPERATORS {
            let selected = for_target(item.operator, kind);
            assert!(
                OPERATORS
                    .iter()
                    .any(|entry| entry.operator == selected && entry.targets.contains(&kind))
            );
        }
    }
}
