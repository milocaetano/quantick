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

/// Every ladder of up to three parts, cut by every amount: whatever position
/// it fills on, no larger share of it is left without a stop, nor with a
/// farther one unless it meets an opposite position. A ladder stays one.
#[test]
fn a_cut_ladder_never_leaves_a_contract_with_less_than_it_had() {
    let (bare, far, near) = (None, Some(50), Some(90));
    let mut options = vec![None];
    for stop in [bare, far, near] {
        for quantity in [None, Some(1), Some(2)] {
            options.push(Some(ExitPart {
                quantity: quantity.map(Decimal::from),
                stop_loss: stop.map(Decimal::from),
                take_profit: Some(Decimal::from(110)),
            }));
        }
    }
    let worse_than = |bracket: &Bracket, open: i64, level: Option<i64>| -> Decimal {
        let level = level.map(Decimal::from);
        (bracket.fitted_parts(Decimal::from(open)).iter())
            .filter(|part| part.stop_loss.is_none() || part.stop_loss < level)
            .filter_map(|part| part.quantity)
            .sum()
    };
    for first in &options {
        for second in &options {
            for third in &options {
                let parts: Vec<ExitPart> = [first, second, third]
                    .into_iter()
                    .flatten()
                    .copied()
                    .collect();
                let sent = Bracket::ladder(&parts).expect("a valid ladder");
                for (total, cut) in [(4, 1), (4, 2), (4, 3), (6, 2)] {
                    let goes = sent.cut(Side::Buy, Decimal::from(total), Decimal::from(cut));
                    assert_eq!(
                        goes.is_laddered(),
                        sent.is_laddered(),
                        "{parts:?}: {goes:?}"
                    );
                    for held in (cut - total + 1)..4 {
                        let row = format!("{parts:?} {total} less {cut} on {held}: {goes:?}");
                        let (was, now) = (total + held, total - cut + held);
                        let no_larger = |level| {
                            worse_than(&goes, now, level) * Decimal::from(was)
                                <= worse_than(&sent, was, level) * Decimal::from(now)
                        };
                        assert!(no_larger(bare), "{row}");
                        assert!(held < 0 || no_larger(near), "{row}");
                    }
                }
            }
        }
    }
}

/// Which contracts go first, for both sides.
#[test]
fn a_cut_takes_the_contracts_without_a_stop_then_the_farthest() {
    let part = |(quantity, stop): (i64, Option<i64>)| ExitPart {
        quantity: Some(Decimal::from(quantity)),
        stop_loss: stop.map(Decimal::from),
        take_profit: Some(Decimal::from(100)),
    };
    for (row, side, total, cut, sent, expected) in [
        (
            "the part without a stop",
            Side::Buy,
            4,
            1,
            vec![(3, None), (1, Some(88))],
            vec![(2, None), (1, Some(88))],
        ),
        (
            "a buy's lowest stop",
            Side::Buy,
            4,
            2,
            vec![(2, Some(50)), (2, Some(90))],
            vec![(2, Some(90))],
        ),
        (
            "a sell's highest stop",
            Side::Sell,
            4,
            1,
            vec![(2, Some(150)), (2, Some(110))],
            vec![(1, Some(150)), (2, Some(110))],
        ),
        (
            "one stop for all: from the last part back",
            Side::Buy,
            6,
            3,
            vec![(2, Some(90)), (2, Some(90)), (2, Some(90))],
            vec![(2, Some(90)), (1, Some(90))],
        ),
        (
            "nothing",
            Side::Buy,
            2,
            0,
            vec![(1, None), (1, Some(90))],
            vec![(1, None), (1, Some(90))],
        ),
    ] {
        let sent: Vec<ExitPart> = sent.into_iter().map(part).collect();
        let sent = Bracket::ladder(&sent).expect("a valid ladder");
        let goes = sent.cut(side, Decimal::from(total), Decimal::from(cut));
        let mut fitted = goes.fitted_parts(Decimal::from(total - cut));
        fitted.retain(|part| part.quantity.is_some());
        let expected: Vec<ExitPart> = expected.into_iter().map(part).collect();
        assert_eq!(fitted, expected, "{row}");
    }
}

#[test]
fn a_ladder_within_a_size_keeps_only_the_parts_that_cover_it() {
    let part = |quantity: Option<i64>, stop: i64| ExitPart {
        quantity: quantity.map(Decimal::from),
        stop_loss: Some(Decimal::from(stop)),
        take_profit: None,
    };
    let ladder = |parts: &[ExitPart]| Bracket::ladder(parts).expect("a ladder");
    let two = ladder(&[part(Some(1), 95), part(Some(1), 90)]);
    // The bracket, the size, and the stops left with their own quantities.
    let rows = [
        (two, 2, two),
        (two, 5, two),
        (two, 1, ladder(&[part(Some(1), 95)])),
        (
            ladder(&[part(None, 95), part(Some(1), 90)]),
            2,
            ladder(&[part(Some(2), 95)]),
        ),
        (ladder(&[part(None, 95)]), 1, ladder(&[part(None, 95)])),
        (two, 0, two),
        (Bracket::none(), 1, Bracket::none()),
    ];
    for (bracket, size, left) in rows {
        assert_eq!(
            bracket.within(Decimal::from(size)),
            left,
            "{bracket:?} within {size}"
        );
    }
}
