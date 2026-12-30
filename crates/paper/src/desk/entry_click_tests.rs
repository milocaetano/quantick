//! A press on an entry sends nothing; only the click it ends as does. Aimed
//! with either key or armed from the ticket, the rule is the same one.

use quantick_engine::Side;
use quantick_trading::EntryKind;

use super::Desk;
use super::cmd::HeldKeys;
use super::geometry::{CLICK_TRAVEL_PX, Point};
use super::gesture::{ArmedPlacement, ChartCommand, ChartFrame, ClickPass};
use super::tests::{LinearAxis, frame, marked_account};
use crate::scratch::ScratchDir;

/// What the hand holds: a key's side, or an armed sell limit.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Entry {
    Shift,
    Alt,
    Armed,
}

const ENTRIES: [Entry; 3] = [Entry::Shift, Entry::Alt, Entry::Armed];
const ARMED: ArmedPlacement = ArmedPlacement {
    side: Side::Sell,
    kind: EntryKind::Limit,
};
/// Price 110, above the mark at 100.
const AT: Point = Point::new(400.0, 100.0);

impl Entry {
    fn desk(self) -> Desk {
        Desk {
            armed: (self == Self::Armed).then_some(ARMED),
            ..Desk::default()
        }
    }

    /// One frame of the held entry: `[pressed, down, released]` at `at`.
    fn frame(self, at: Point, [pressed, down, released]: [bool; 3]) -> ChartFrame {
        ChartFrame {
            primary_down: down,
            primary_released: released,
            keys: HeldKeys {
                shift: self == Self::Shift,
                alt: self == Self::Alt,
                ..HeldKeys::default()
            },
            ..frame(at, false, pressed)
        }
    }

    /// What a click sends at `raw_price`, above the mark.
    fn order(self, raw_price: f64) -> ChartCommand {
        let resting = |side, kind| ChartCommand::PlaceResting {
            side,
            kind,
            raw_price,
        };
        match self {
            Self::Shift => resting(Side::Buy, EntryKind::Stop),
            Self::Alt => resting(Side::Sell, EntryKind::Limit),
            Self::Armed => ChartCommand::PlaceArmed {
                armed: ARMED,
                raw_price,
            },
        }
    }
}

pub(super) const PRESS: [bool; 3] = [true, true, false];
pub(super) const HOLD: [bool; 3] = [false, true, false];
pub(super) const RELEASE: [bool; 3] = [false, false, true];
pub(super) const IDLE: [bool; 3] = [false; 3];

fn below(y: f32) -> Point {
    Point::new(AT.x, AT.y + y)
}

/// Every command `frames` got out of `desk`, in order.
fn sent(desk: &mut Desk, frames: impl IntoIterator<Item = ChartFrame>) -> Vec<ChartCommand> {
    let dir = ScratchDir::new("entry-click");
    let account = marked_account(&dir);
    let commands = frames.into_iter().filter_map(|frame| {
        desk.handle_input(&account, &frame, Some(&LinearAxis))
            .command
    });
    commands.collect()
}

/// The rows that went wrong, all of them: one failing row hides no other.
#[derive(Default)]
pub(super) struct Wrong(Vec<String>);

impl Wrong {
    pub(super) fn check<T: PartialEq + std::fmt::Debug>(&mut self, got: &T, want: &T, row: &str) {
        if got != want {
            self.0.push(format!("{row}: got {got:?}, want {want:?}"));
        }
    }

    #[track_caller]
    pub(super) fn none(self) {
        assert!(self.0.is_empty(), "{:#?}", self.0);
    }
}

#[test]
fn only_the_release_of_a_click_sends_and_at_its_own_price() {
    let mut wrong = Wrong::default();
    for entry in ENTRIES {
        let f = |at, button| entry.frame(at, button);
        let far = below(CLICK_TRAVEL_PX + 0.5);
        let rows = [
            ("press", vec![f(AT, PRESS)], vec![]),
            ("still held", vec![f(AT, PRESS), f(AT, HOLD)], vec![]),
            (
                "click",
                vec![f(AT, PRESS), f(AT, HOLD), f(AT, RELEASE), f(AT, IDLE)],
                vec![entry.order(110.0)],
            ),
            (
                "click in one frame",
                vec![f(AT, IDLE), f(AT, [true, false, true]), f(AT, IDLE)],
                vec![entry.order(110.0)],
            ),
            (
                "a hand that trembles keeps the press's price",
                vec![f(AT, PRESS), f(below(CLICK_TRAVEL_PX), RELEASE)],
                vec![entry.order(110.0)],
            ),
            (
                "drag",
                vec![f(AT, PRESS), f(far, HOLD), f(far, RELEASE), f(far, IDLE)],
                vec![],
            ),
            (
                "flick seen only at its release",
                vec![f(AT, PRESS), f(far, RELEASE)],
                vec![],
            ),
            (
                "sideways drag",
                vec![f(AT, PRESS), f(Point::new(440.0, AT.y), RELEASE)],
                vec![],
            ),
            (
                "drag and back",
                vec![f(AT, PRESS), f(far, HOLD), f(AT, HOLD), f(AT, RELEASE)],
                vec![],
            ),
            (
                "a release never seen",
                vec![f(AT, PRESS), f(AT, IDLE), f(AT, RELEASE)],
                vec![],
            ),
            (
                "the next press in the release's frame",
                vec![f(AT, PRESS), f(AT, [true, true, true]), f(AT, RELEASE)],
                vec![entry.order(110.0)],
            ),
        ];
        for (what, frames, want) in rows {
            let got = sent(&mut entry.desk(), frames);
            wrong.check(&got, &want, &format!("{entry:?}: {what}"));
        }
    }
    wrong.none();
}

/// The press counts from where the button went down, not from where its frame
/// left the pointer, and only while the pane's own passes follow one another.
#[test]
fn the_press_counts_from_its_own_point_and_through_every_pass() {
    let mut wrong = Wrong::default();
    let pass = |frame: ChartFrame, pass, pressed_at| ChartFrame {
        click: ClickPass {
            pass,
            pressed_at,
            lost: false,
            covered: false,
        },
        ..frame
    };
    let far = Some(below(-40.0));
    for entry in ENTRIES {
        let f = |button| entry.frame(AT, button);
        let click = [true, false, true];
        let rows = [
            ("a drag in one frame", vec![pass(f(click), 1, far)], 0),
            (
                "a click in one frame",
                vec![pass(f(IDLE), 0, None), pass(f(click), 1, Some(AT))],
                1,
            ),
            (
                "a drag begun in the press's frame",
                vec![pass(f(PRESS), 1, far), pass(f(RELEASE), 2, None)],
                0,
            ),
            (
                "every pass",
                vec![
                    pass(f(PRESS), 1, Some(AT)),
                    pass(f(HOLD), 2, None),
                    pass(f(RELEASE), 3, None),
                ],
                1,
            ),
            (
                "off screen on the way",
                vec![pass(f(PRESS), 1, Some(AT)), pass(f(RELEASE), 3, None)],
                0,
            ),
        ];
        for (what, frames, orders) in rows {
            let got = sent(&mut entry.desk(), frames);
            wrong.check(&got.len(), &orders, &format!("{entry:?}: {what}"));
        }
    }
    wrong.none();
}

/// A slow click never pans: the press holds the chart until the hand travels.
#[test]
fn the_press_holds_the_chart_until_the_hand_travels() {
    let mut wrong = Wrong::default();
    let dir = ScratchDir::new("entry-click-owned");
    let account = marked_account(&dir);
    let far = below(CLICK_TRAVEL_PX + 0.5);
    for entry in ENTRIES {
        let mut desk = entry.desk();
        let steps = [
            (AT, PRESS, true),
            (below(1.0), HOLD, true),
            (far, HOLD, false),
        ];
        for (at, button, owned) in steps {
            let frame = entry.frame(at, button);
            let outcome = desk.handle_input(&account, &frame, Some(&LinearAxis));
            wrong.check(&outcome.owned, &owned, &format!("{entry:?} at {at:?}"));
        }
    }
    wrong.none();
}

/// Whatever takes the entry away between the press and the release takes it for
/// good: having it back by the release sends nothing.
#[test]
fn an_entry_lost_on_the_way_sends_nothing() {
    type Spoil = fn(&mut ChartFrame);
    let mut wrong = Wrong::default();
    let rows: [(&str, Spoil); 7] = [
        ("focus", |f| f.click.lost = true),
        ("chrome", |f| f.on_chrome = true),
        ("layer", |f| f.layer_visible = false),
        ("pointer", |f| f.pointer = None),
        ("another pane", |f| f.pane = 7),
        ("another pane's hidden layer", |f| {
            (f.pane, f.layer_visible) = (7, false);
        }),
        ("the button", |f| f.primary_down = false),
    ];
    for entry in ENTRIES {
        for (what, spoil) in rows {
            for at in [1, 2] {
                let mut frames = [PRESS, HOLD, RELEASE].map(|button| entry.frame(AT, button));
                if at == 2 && what == "the button" {
                    continue;
                }
                spoil(&mut frames[at]);
                let got = sent(&mut entry.desk(), frames);
                let row = format!("{entry:?}: lost the {what} in frame {at}");
                wrong.check(&got, &vec![], &row);
            }
        }
    }
    for (what, middle) in [
        ("no key", HeldKeys::default()),
        ("the other key", Entry::Alt.frame(AT, HOLD).keys),
    ] {
        let mut frames = [PRESS, HOLD, RELEASE].map(|button| Entry::Shift.frame(AT, button));
        frames[1].keys = middle;
        let got = sent(&mut Desk::default(), frames);
        wrong.check(&got, &vec![], what);
    }
    wrong.none();
}

/// A docked chart under a floating one runs its own pass in every frame, with
/// the pointer on what floats over it: that pass ends no press.
#[test]
fn the_pass_of_a_covered_pane_leaves_the_press_alone() {
    let mut wrong = Wrong::default();
    for entry in ENTRIES {
        let frames = [PRESS, HOLD, RELEASE].into_iter().flat_map(|button| {
            let float = entry.frame(AT, button);
            let docked = ChartFrame {
                pane: 7,
                on_chrome: true,
                ..float
            };
            [docked, float]
        });
        let got = sent(&mut entry.desk(), frames);
        wrong.check(&got, &vec![entry.order(110.0)], &format!("{entry:?}"));
    }
    wrong.none();
}

/// What the desk is told between two frames: Escape and a new timeline end the
/// press; a pan told late, from before the press, does not.
#[test]
fn escape_and_a_new_timeline_end_the_press() {
    type Told = fn(&mut Desk);
    let mut wrong = Wrong::default();
    let rows: [(&str, Told, usize); 3] = [
        (
            "the pan before the press",
            |desk| desk.follow_pan(0, true),
            1,
        ),
        ("escape", |desk| assert!(desk.cancel_gesture()), 0),
        ("timeline", Desk::reset_timeline, 0),
    ];
    for entry in ENTRIES {
        for (what, told, orders) in rows {
            let mut desk = entry.desk();
            let pressed = sent(&mut desk, [entry.frame(AT, PRESS)]);
            wrong.check(&pressed, &vec![], &format!("{entry:?}: the press"));
            told(&mut desk);
            let got = sent(&mut desk, [entry.frame(AT, RELEASE)]);
            wrong.check(&got.len(), &orders, &format!("{entry:?}: {what}"));
        }
    }
    wrong.none();
}

/// A drag leaves the ticket armed, and the click after it sends one order.
#[test]
fn an_armed_drag_keeps_the_ticket_armed() {
    let mut desk = Entry::Armed.desk();
    let far = below(40.0);
    let drag = [(AT, PRESS), (far, HOLD), (far, RELEASE)];
    let click = [(far, PRESS), (far, RELEASE)];
    let frames = |steps: &[(Point, [bool; 3])]| {
        let frames = steps.iter().map(|(at, b)| Entry::Armed.frame(*at, *b));
        frames.collect::<Vec<_>>()
    };
    assert_eq!(sent(&mut desk, frames(&drag)), []);
    assert_eq!(desk.armed, Some(ARMED));
    let click = sent(&mut desk, frames(&click));
    assert_eq!(click, [Entry::Armed.order(106.0)]);
}
