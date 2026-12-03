use super::*;

const HELD: PopupInput = PopupInput {
    ctrl_alone: true,
    chord: false,
    pressed_outside: false,
    held_inside: false,
    over_chart: true,
    now: 0.0,
};

fn at(now: f64) -> PopupInput {
    PopupInput { now, ..HELD }
}

/// Each row walks one frame sequence from `Closed` and names where it ends.
#[test]
fn the_popup_opens_only_for_ctrl_held_alone_over_the_chart() {
    let due = POPUP_HOLD_S;
    for (row, frames, can_open, expected) in [
        (
            "held long enough opens",
            vec![at(0.0), at(due)],
            true,
            FavoritesPopup::Open,
        ),
        (
            "held too briefly waits",
            vec![at(0.0), at(due / 2.0)],
            true,
            FavoritesPopup::Waiting { since: 0.0 },
        ),
        (
            "no favorites never opens",
            vec![at(0.0), at(due)],
            false,
            FavoritesPopup::Waiting { since: 0.0 },
        ),
        (
            "off the chart waits",
            vec![
                at(0.0),
                PopupInput {
                    over_chart: false,
                    ..at(due)
                },
            ],
            true,
            FavoritesPopup::Waiting { since: 0.0 },
        ),
        (
            "a chord at the press spends it",
            vec![
                PopupInput {
                    chord: true,
                    ..at(0.0)
                },
                at(due),
            ],
            true,
            FavoritesPopup::Spent,
        ),
        (
            "a chord while waiting spends it",
            vec![
                at(0.0),
                PopupInput {
                    chord: true,
                    ..at(0.1)
                },
                at(due),
            ],
            true,
            FavoritesPopup::Spent,
        ),
        (
            "a press while waiting spends it",
            vec![
                at(0.0),
                PopupInput {
                    pressed_outside: true,
                    ..at(0.1)
                },
                at(due),
            ],
            true,
            FavoritesPopup::Spent,
        ),
        (
            "a key while open closes it",
            vec![
                at(0.0),
                at(due),
                PopupInput {
                    chord: true,
                    ..at(1.0)
                },
            ],
            true,
            FavoritesPopup::Spent,
        ),
        (
            "a press outside the open popup closes it",
            vec![
                at(0.0),
                at(due),
                PopupInput {
                    pressed_outside: true,
                    ..at(1.0)
                },
            ],
            true,
            FavoritesPopup::Spent,
        ),
        (
            "releasing Ctrl closes it",
            vec![
                at(0.0),
                at(due),
                PopupInput {
                    ctrl_alone: false,
                    ..at(1.0)
                },
            ],
            true,
            FavoritesPopup::Closed,
        ),
        (
            "a click begun on an item outlives the Ctrl release",
            vec![
                at(0.0),
                at(due),
                PopupInput {
                    ctrl_alone: false,
                    held_inside: true,
                    ..at(1.0)
                },
            ],
            true,
            FavoritesPopup::Open,
        ),
        (
            "releasing Ctrl rearms a spent popup",
            vec![
                PopupInput {
                    chord: true,
                    ..at(0.0)
                },
                PopupInput {
                    ctrl_alone: false,
                    ..at(0.1)
                },
                at(0.2),
            ],
            true,
            FavoritesPopup::Waiting { since: 0.2 },
        ),
    ] {
        let state = frames
            .into_iter()
            .fold(FavoritesPopup::Closed, |state, input| {
                state.step(input, can_open)
            });
        assert_eq!(state, expected, "{row}");
    }
}

#[test]
fn an_open_popup_closes_when_it_can_no_longer_offer_anything() {
    let open = FavoritesPopup::Open;
    assert_eq!(open.step(at(1.0), false), FavoritesPopup::Spent);
}

#[test]
fn only_a_wait_short_of_its_hold_asks_for_a_wakeup() {
    assert_eq!(
        FavoritesPopup::Waiting { since: 0.0 }.wakeup(0.05),
        Some(POPUP_HOLD_S - 0.05)
    );
    assert_eq!(FavoritesPopup::Waiting { since: 1.0 }.wakeup(9.0), None);
    for idle in [
        FavoritesPopup::Closed,
        FavoritesPopup::Open,
        FavoritesPopup::Spent,
    ] {
        assert_eq!(idle.wakeup(1.0), None, "{idle:?}");
    }
}
