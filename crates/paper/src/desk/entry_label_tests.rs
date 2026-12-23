//! No order goes out without its label, nor different from the label last shown:
//! what changes in the release's own frame has no label yet, so it sends nothing.

use quantick_engine::Trade;
use quantick_trading::{Bracket, EntryKind};
use rust_decimal::Decimal;

use super::cmd::CmdEntryKind;
use super::entry_click_tests::{HOLD, IDLE, PRESS, RELEASE, Wrong};
use super::entry_press_tests::{Hand, hands};
use super::gesture::{ChartCommand, ChartFrame, ClickRefusal};
use super::tests::{LinearAxis, marked_account, print};
use super::{Desk, PaperAccount};
use crate::scratch::ScratchDir;

/// The press and the release in one frame.
const WHOLE: [bool; 3] = [true, false, true];

/// What one pass finds changed.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Change {
    Nothing,
    /// The wheel rolls one notch out.
    Roll,
    /// The wheel is pressed, which puts the ruler away.
    Middle,
    /// A print ten times finer than the tape so far: the automatic step follows.
    FinerPrint,
}
use Change::{FinerPrint, Middle, Nothing, Roll};

/// What each pass finds, and the distance sent, if an order is.
type Row = (
    &'static str,
    &'static [([bool; 3], Change)],
    Option<Decimal>,
);

impl Hand {
    /// One pass of the button, with `change` in its frame.
    fn pass(
        self,
        desk: &mut Desk,
        account: &mut PaperAccount,
        button: [bool; 3],
        change: Change,
    ) -> Option<ChartCommand> {
        if change == FinerPrint {
            account.seed(&Trade {
                price: Decimal::new(1005, 1),
                ..print(1, 100)
            });
        }
        let frame = ChartFrame {
            scroll_y: if change == Roll { 40.0 } else { 0.0 },
            middle_pressed: change == Middle,
            ..self.frame(button)
        };
        desk.handle_input(account, &frame, Some(&LinearAxis))
            .command
    }

    /// The pair `distance` either side of the price.
    fn pair(self, distance: Decimal) -> Bracket {
        let price = Decimal::from(self.price);
        let (low, high) = (Some(price - distance), Some(price + distance));
        match self.side {
            quantick_engine::Side::Buy => Bracket::whole(low, high),
            quantick_engine::Side::Sell => Bracket::whole(high, low),
        }
    }
}

/// The brackets resting once `command` is carried out.
fn rested(
    desk: &mut Desk,
    account: &mut PaperAccount,
    command: Option<ChartCommand>,
) -> Vec<Bracket> {
    if let Some(command) = command {
        // A refusal is told; what rests is what the row asks about.
        let _ = desk.carry_out(account, command);
    }
    (account.working_orders().iter())
        .map(|order| order.bracket)
        .collect()
}

/// The ruler stands at two notches when the button goes down. What a held frame
/// showed is sent; what comes with the release is not, and the trader is told.
#[test]
fn a_ruler_that_moves_is_sent_only_once_its_label_showed() {
    let rows: [Row; 11] = [
        (
            "nothing",
            &[(PRESS, Nothing), (HOLD, Nothing), (RELEASE, Nothing)],
            Some(Decimal::TWO),
        ),
        (
            "a roll while held",
            &[(PRESS, Nothing), (HOLD, Roll), (RELEASE, Nothing)],
            Some(Decimal::from(3)),
        ),
        (
            "a roll in the press's frame",
            &[(PRESS, Roll), (RELEASE, Nothing)],
            Some(Decimal::from(3)),
        ),
        (
            "a roll in the release's frame",
            &[(PRESS, Nothing), (HOLD, Nothing), (RELEASE, Roll)],
            None,
        ),
        (
            "a wheel press while held",
            &[(PRESS, Nothing), (HOLD, Middle), (RELEASE, Nothing)],
            Some(Decimal::ZERO),
        ),
        (
            "a wheel press in the release's frame",
            &[(PRESS, Nothing), (HOLD, Nothing), (RELEASE, Middle)],
            None,
        ),
        (
            "a new step while held",
            &[(PRESS, Nothing), (HOLD, FinerPrint), (RELEASE, Nothing)],
            Some(Decimal::new(2, 1)),
        ),
        (
            "a new step in the release's frame",
            &[(PRESS, Nothing), (HOLD, Nothing), (RELEASE, FinerPrint)],
            None,
        ),
        ("one frame", &[(WHOLE, Nothing)], Some(Decimal::TWO)),
        ("one frame with a roll", &[(WHOLE, Roll)], None),
        (
            "one frame right after a refused roll",
            &[(PRESS, Nothing), (RELEASE, Roll), (WHOLE, Nothing)],
            None,
        ),
    ];
    let mut wrong = Wrong::default();
    let aims = hands().into_iter().filter(|hand| !hand.armed);
    // Alone, and floating over a docked chart that runs its own pass first.
    for (hand, floats) in aims.flat_map(|hand| [(hand, false), (hand, true)]) {
        for (what, passes, distance) in rows {
            let row = format!("{hand:?}, floating {floats}: {what}");
            let dir = ScratchDir::new("entry-label-ruler");
            let mut account = marked_account(&dir);
            let mut desk = hand.desk();
            desk.ruler.set_ticks(2);
            hand.pass(&mut desk, &mut account, IDLE, Nothing);
            let mut sent = None;
            for (button, change) in passes {
                if floats {
                    let docked = ChartFrame {
                        pane: 7,
                        on_chrome: true,
                        ..hand.frame(*button)
                    };
                    desk.handle_input(&account, &docked, Some(&LinearAxis));
                }
                sent = hand.pass(&mut desk, &mut account, *button, *change);
                let shown = (desk.gesture.cmd_preview).map(|aim| aim.bracket);
                let refused = ChartCommand::Refuse(ClickRefusal::ProtectionChanged);
                wrong.check(&shown.is_none(), &(sent == Some(refused)), &row);
            }
            let last = desk.gesture.cmd_preview.map(|aim| aim.bracket);
            let want: Vec<_> = (distance.into_iter())
                .map(|distance| {
                    if distance.is_zero() {
                        Bracket::none()
                    } else {
                        hand.pair(distance)
                    }
                })
                .collect();
            wrong.check(&last.into_iter().collect(), &want, &row);
            let resting = rested(&mut desk, &mut account, sent);
            wrong.check(&resting, &want, &row);
        }
    }
    wrong.none();
}

/// A typed stop changed under the press. The held key's label shows it, so one
/// frame is enough; an armed ticket has no label, so nothing is sent.
#[test]
fn a_typed_stop_that_changes_is_sent_only_once_its_label_showed() {
    let mut wrong = Wrong::default();
    for hand in hands() {
        for (offsets, stop) in [
            (["5", "5"], Some(5)),
            (["7", "7"], (!hand.armed).then_some(7)),
            (["7", "5"], None),
            (["5", "7"], None),
        ] {
            let row = format!("{hand:?}: {offsets:?}");
            let dir = ScratchDir::new("entry-label-typed");
            let mut account = marked_account(&dir);
            let mut desk = hand.desk();
            desk.ticket.stop_offset_text = "5".to_owned();
            hand.pass(&mut desk, &mut account, PRESS, Nothing);
            let mut sent = None;
            for (button, offset) in [HOLD, RELEASE].into_iter().zip(offsets) {
                desk.ticket.stop_offset_text = offset.to_owned();
                sent = hand.pass(&mut desk, &mut account, button, Nothing);
            }
            let refused = ChartCommand::Refuse(ClickRefusal::ProtectionChanged);
            let command = if stop.is_some() {
                hand.order()
            } else {
                refused
            };
            wrong.check(&sent, &Some(command), &row);
            let stops: Vec<_> = (rested(&mut desk, &mut account, sent).iter())
                .map(Bracket::stop_loss)
                .collect();
            let want: Vec<_> = (stop.into_iter())
                .map(|stop| hand.pair(Decimal::from(stop)).stop_loss())
                .collect();
            wrong.check(&stops, &want, &row);
        }
    }
    wrong.none();
}

/// A setting that no longer lets the pressed kind rest takes the label away, so
/// nothing is sent, even with the setting back by the release. An armed ticket
/// states its own kind.
#[test]
fn a_kind_that_changes_under_the_press_sends_nothing() {
    let mut wrong = Wrong::default();
    for hand in hands() {
        let (own, other) = match hand.kind {
            EntryKind::Limit => (CmdEntryKind::Limit, CmdEntryKind::Stop),
            _ => (CmdEntryKind::Stop, CmdEntryKind::Limit),
        };
        for (kinds, sends) in [
            ([CmdEntryKind::Auto, CmdEntryKind::Auto], true),
            ([own, own], true),
            ([other, other], false),
            ([CmdEntryKind::Auto, other], false),
            ([other, CmdEntryKind::Auto], false),
        ] {
            let row = format!("{hand:?}: {kinds:?}");
            let dir = ScratchDir::new("entry-label-kind");
            let mut account = marked_account(&dir);
            let mut desk = hand.desk();
            hand.pass(&mut desk, &mut account, PRESS, Nothing);
            let mut sent = None;
            for (button, kind) in [HOLD, RELEASE].into_iter().zip(kinds) {
                desk.cmd_trading.kind = kind;
                sent = hand.pass(&mut desk, &mut account, button, Nothing);
            }
            let sends = sends || hand.armed;
            let shows = desk.gesture.cmd_preview.is_some();
            wrong.check(&shows, &(sends && !hand.armed), &row);
            let want = if sends {
                hand.order()
            } else {
                ChartCommand::Refuse(ClickRefusal::KindChanged)
            };
            wrong.check(&sent, &Some(want), &row);
        }
    }
    wrong.none();
}

/// The tape shows a finer price during the click: the order keeps the price the
/// label said, not the finer one under the hand.
#[test]
fn a_finer_tick_keeps_the_pressed_price() {
    let mut wrong = Wrong::default();
    for hand in hands() {
        // Four pixels up: 0.4 over the whole price the label rounds to.
        let mut off = hand;
        off.y -= 4.0;
        let row = format!("{off:?}");
        let price = Decimal::from(hand.price);
        let dir = ScratchDir::new("entry-label-tick");
        let mut account = marked_account(&dir);
        let mut desk = off.desk();
        let mut sent = None;
        for (button, change) in [(PRESS, Nothing), (HOLD, FinerPrint), (RELEASE, Nothing)] {
            sent = off.pass(&mut desk, &mut account, button, change);
            let shown = desk.gesture.cmd_preview.map(|aim| aim.price);
            wrong.check(&shown, &(!hand.armed).then_some(price), &row);
        }
        rested(&mut desk, &mut account, sent);
        let prices: Vec<_> = (account.working_orders().iter())
            .map(|order| order.price)
            .collect();
        wrong.check(&prices, &vec![Some(price)], &row);
    }
    wrong.none();
}

/// The trader reads which part changed.
#[test]
fn each_refusal_names_what_changed() {
    let dir = ScratchDir::new("entry-label-words");
    let mut account = marked_account(&dir);
    let mut desk = Desk::default();
    for (refusal, words) in [
        (ClickRefusal::SizeChanged, "the order's size changed"),
        (ClickRefusal::KindChanged, "the order type setting changed"),
        (
            ClickRefusal::ProtectionChanged,
            "the stop or target changed",
        ),
    ] {
        let told = desk.carry_out(&mut account, ChartCommand::Refuse(refusal));
        assert_eq!(
            told.map_err(|message| message.to_string()),
            Err(format!("SIM: nothing sent - {words} during the click"))
        );
    }
}
