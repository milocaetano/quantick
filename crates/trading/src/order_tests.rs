use super::*;

/// A ladder's parts as the venue protects them: written slices up to what
/// is left, the last part the remainder, and a part written as "the rest"
/// (`None`) the size it really covers, never a made-up one.
#[test]
fn fitted_parts_size_each_rung_by_what_the_venue_protects() {
    let part = |quantity: Option<i64>| ExitPart {
        quantity: quantity.map(Decimal::from),
        stop_loss: Some(Decimal::from(90)),
        take_profit: None,
    };
    for (row, written, total, expected) in [
        (
            "written slices",
            vec![Some(1), Some(2)],
            3,
            vec![Some(1), Some(2)],
        ),
        (
            "the rest, last",
            vec![Some(1), None],
            3,
            vec![Some(1), Some(2)],
        ),
        (
            "the rest, first",
            vec![None, Some(1)],
            3,
            vec![Some(3), None],
        ),
        (
            "averaged in",
            vec![Some(1), Some(2)],
            5,
            vec![Some(1), Some(4)],
        ),
        (
            "partial fill",
            vec![Some(2), Some(2)],
            1,
            vec![Some(1), None],
        ),
    ] {
        let parts: Vec<ExitPart> = written.into_iter().map(part).collect();
        let fitted: Vec<Option<Decimal>> = Bracket::ladder(&parts)
            .expect("a valid ladder")
            .fitted_parts(Decimal::from(total))
            .iter()
            .map(|part| part.quantity)
            .collect();
        let expected: Vec<Option<Decimal>> =
            expected.into_iter().map(|q| q.map(Decimal::from)).collect();
        assert_eq!(fitted, expected, "{row}");
    }
}
