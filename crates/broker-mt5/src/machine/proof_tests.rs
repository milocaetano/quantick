use rust_decimal::Decimal;

use super::Proof;

enum Step {
    /// A deal, bought positive.
    Deal(i64),
    /// The same, and it opens the position.
    Open(i64),
    /// The list shows this net.
    List(i64),
    /// The trader accepts what the list shows in place of what the book holds.
    Accept,
}
use Step::{Accept, Deal, List, Open};

#[test]
fn a_position_is_gone_only_once_the_deals_took_off_all_that_was_listed() {
    let cases: [(&str, i64, &[Step], bool); 37] = [
        ("wrong once", 2, &[List(0)], false),
        ("wrong for long", 2, &[List(0), List(0), List(0)], false),
        (
            "wrong, right, wrong",
            2,
            &[List(0), List(2), List(0)],
            false,
        ),
        ("wrong and accepted", 2, &[List(0), Accept, List(0)], false),
        ("closed in part", 2, &[Deal(-1), List(0)], false),
        (
            "more listed than dealt",
            2,
            &[List(3), Deal(-2), List(0)],
            false,
        ),
        ("first list wrong", 0, &[List(0), List(0)], false),
        (
            "first list wrong, then right",
            0,
            &[List(2), List(0)],
            false,
        ),
        (
            "first list wrong, then added to",
            0,
            &[Deal(1), Deal(-1), List(0)],
            false,
        ),
        (
            "opened and closed unlisted",
            0,
            &[Open(2), Deal(-2), List(0)],
            true,
        ),
        (
            "listed before the deals that opened and closed it",
            0,
            &[List(1), Open(1), Deal(-1), List(0)],
            true,
        ),
        (
            "another one listed before it opened",
            0,
            &[List(5), Open(1), Deal(-1), List(0)],
            false,
        ),
        ("opened, not listed yet", 0, &[Open(2), List(0)], false),
        ("closed", 2, &[Deal(-2), List(0)], true),
        ("in parts", 3, &[Deal(-1), List(2), Deal(-2), List(0)], true),
        ("deal late", 2, &[List(0), List(0), Deal(-2), List(0)], true),
        ("list late", 2, &[Deal(-2), List(2), List(2), List(0)], true),
        (
            "listed between two deals",
            5,
            &[Deal(-3), Deal(-2), List(2), List(0)],
            true,
        ),
        (
            "listed before its deal",
            3,
            &[List(1), Deal(-2), Deal(-1), List(0)],
            true,
        ),
        (
            "turned, then closed",
            2,
            &[Deal(-5), List(-3), Deal(3), List(0)],
            true,
        ),
        (
            "accepted, then its deal",
            2,
            &[List(0), Accept, Deal(-2), List(0)],
            true,
        ),
        (
            "accepted, then another one closed",
            2,
            &[List(0), Accept, Deal(1), List(1), Deal(-1), List(0)],
            true,
        ),
        (
            "closed, and an older list accepted",
            2,
            &[Deal(-2), List(2), Accept, List(2), List(0)],
            true,
        ),
        (
            "a part accepted, then its deal",
            2,
            &[List(1), Accept, List(1), Deal(-1), List(0)],
            false,
        ),
        (
            "a part accepted for long, then the rest closed",
            2,
            &[
                List(1),
                Accept,
                List(1),
                List(1),
                List(1),
                List(1),
                List(1),
                Deal(-1),
                List(0),
            ],
            true,
        ),
        (
            "added to, an older list accepted, then taken off",
            2,
            &[Deal(2), List(2), Accept, List(2), Deal(-2), List(0)],
            false,
        ),
        (
            "closed, an older list accepted, then another one opened",
            -2,
            &[Deal(2), List(-2), Accept, List(-2), Deal(2), List(0)],
            false,
        ),
        (
            "gone and accepted, added to, and an older list",
            2,
            &[List(0), Accept, Deal(2), List(2), Deal(-2), List(0)],
            false,
        ),
        (
            "a deal never read, the difference accepted, then closed in part",
            2,
            &[List(3), Accept, Deal(-1), List(2), Deal(-1), List(0)],
            false,
        ),
        (
            "gone and accepted, another one turned",
            2,
            &[List(0), Accept, Deal(2), List(2), Deal(-4), List(0)],
            false,
        ),
        (
            "a deal never read, closed in part, the difference accepted",
            2,
            &[
                List(4),
                List(4),
                Deal(-2),
                List(2),
                List(2),
                Accept,
                List(0),
            ],
            false,
        ),
        (
            "the same, and nothing accepted",
            2,
            &[List(4), List(4), Deal(-2), List(2), List(2), List(0)],
            false,
        ),
        // It may be a late deal of the difference: the exit stays.
        (
            "a deal never read, the difference accepted, closed at once",
            2,
            &[List(3), Accept, Deal(-3), List(0)],
            false,
        ),
        (
            "the same, and the next position listed for long",
            2,
            &[
                List(3),
                Accept,
                Deal(-3),
                List(0),
                Deal(1),
                List(1),
                List(1),
                List(1),
                List(1),
                List(1),
                Deal(-1),
                List(0),
            ],
            true,
        ),
        (
            "closed in parts, the older lists accepted",
            2,
            &[Deal(-1), List(2), Accept, Deal(-1), List(1), List(0)],
            true,
        ),
        (
            "accepted, its deal read, then the next one late",
            3,
            &[
                List(2),
                Accept,
                Deal(-1),
                List(2),
                List(1),
                Deal(-1),
                List(0),
            ],
            false,
        ),
        (
            "opened since a flat start, and closed",
            0,
            &[Deal(1), List(1), Deal(-1), List(0)],
            true,
        ),
    ];
    for (name, start, steps, gone) in cases {
        let (mut shown, mut booked) = (Decimal::from(start), Decimal::from(start));
        let mut proof = Proof::first(shown, None);
        for step in steps {
            match *step {
                Deal(quantity) => {
                    booked += Decimal::from(quantity);
                    proof.deal(Decimal::from(quantity), 1);
                }
                Open(quantity) => {
                    booked += Decimal::from(quantity);
                    proof.opens();
                    proof.deal(Decimal::from(quantity), 1);
                }
                List(net) => {
                    shown = Decimal::from(net);
                    proof.listed(shown, booked);
                }
                Accept => {
                    booked = shown;
                    proof.accept(shown);
                }
            }
        }
        assert_eq!(proof.holds(shown), gone, "{name}");
    }
}

/// After a first list of nothing no close is proven, but a waiting close goes by
/// what the deals most likely left.
#[test]
fn what_a_waiting_close_takes_as_open_after_an_empty_first_list() {
    let cases: [(&str, &[Step], i64); 6] = [
        ("listed", &[List(2), List(0)], 2),
        ("closed", &[List(2), Deal(-2), List(0)], 0),
        (
            "closed, the list behind",
            &[List(2), Deal(-2), List(2), List(0)],
            0,
        ),
        ("closed in part", &[List(-3), Deal(1), List(0)], -2),
        ("turned", &[List(1), Deal(-3), List(0)], 0),
        ("listed anew", &[List(1), Deal(-1), List(-2), List(0)], -2),
    ];
    for (name, steps, open) in cases {
        let mut proof = Proof::first(Decimal::ZERO, None);
        let mut booked = Decimal::ZERO;
        for step in steps {
            match *step {
                List(net) => proof.listed(Decimal::from(net), booked),
                Deal(quantity) => {
                    booked += Decimal::from(quantity);
                    proof.deal(Decimal::from(quantity), 1);
                }
                Open(_) | Accept => unreachable!("not used here"),
            }
        }
        assert_eq!(proof.net(), Decimal::from(open), "{name}");
        assert!(!proof.holds(Decimal::ZERO), "{name}");
    }
}
