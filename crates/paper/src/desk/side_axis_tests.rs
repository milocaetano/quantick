//! The trail and the tape of one pane on axes that never agree: a price read
//! on one side never prices an order on the other.

use quantick_engine::Side;
use quantick_trading::EntryKind;
use rust_decimal::Decimal;

use super::geometry::{CREATE_DECIDE_THRESHOLD_PX, Point, PriceAxis};
use super::gesture::{ChartCommand, ChartFrame};
use super::tests::{frame, held, print};
use super::{Desk, InputOutcome};
use crate::PaperAccount;
use crate::scratch::ScratchDir;

/// 100 at row 200, on the tape at twice the trail's pixels per point.
struct Axis {
    tape: bool,
}

impl PriceAxis for Axis {
    fn y(&self, price: f64) -> f32 {
        (200.0 - (price - 100.0) * if self.tape { 20.0 } else { 10.0 }) as f32
    }

    fn price_at(&self, y: f32) -> f64 {
        100.0 + (200.0 - f64::from(y)) / if self.tape { 20.0 } else { 10.0 }
    }

    fn is_inverted(&self) -> bool {
        false
    }
}

/// Row 300 over the trail, 90 there, and over the tape, 95 there.
const TRAIL: (bool, Point, i64) = (false, Point::new(200.0, 300.0), 90);
const TAPE: (bool, Point, i64) = (true, Point::new(700.0, 300.0), 95);

fn account(dir: &ScratchDir) -> PaperAccount {
    let mut account = PaperAccount::with_trades_dir(dir.path().to_path_buf());
    account.set_symbol("SIDES");
    account.seed(&print(0, 100));
    account
}

/// One frame on the axis of the side the pane names.
fn drive(desk: &mut Desk, account: &PaperAccount, tape: bool, frame: ChartFrame) -> InputOutcome {
    desk.handle_input(account, &ChartFrame { tape, ..frame }, Some(&Axis { tape }))
}

/// Over the divider bare, or with the button held, which keeps the side it
/// went down on until its release: either way the aim starts again.
#[test]
fn an_aim_crossing_the_divider_starts_again_on_the_other_axis() {
    let dir = ScratchDir::new("side-axis-aim");
    let account = account(&dir);
    for (from, to, held) in [
        (TRAIL, TAPE, false),
        (TAPE, TRAIL, false),
        (TRAIL, TAPE, true),
        (TAPE, TRAIL, true),
    ] {
        let mut desk = Desk::default();
        let mut aim = |tape, at, held, click| {
            let frame = ChartFrame {
                primary_down: held,
                ..frame(at, true, click)
            };
            let command = drive(&mut desk, &account, tape, frame).command;
            let aim = desk.gesture.cmd_preview.expect("an aim");
            assert_eq!(aim.tape, tape);
            (aim.price, command)
        };
        assert_eq!(aim(from.0, from.1, held, false).0, Decimal::from(from.2));
        if held {
            assert_eq!(aim(from.0, to.1, held, false).0, Decimal::from(from.2));
        }
        aim(to.0, to.1, false, false);
        let (price, click) = aim(to.0, to.1, false, true);
        assert_eq!(price, Decimal::from(to.2));
        assert!(
            matches!(click, Some(ChartCommand::PlaceResting { raw_price, .. })
                if account.snap(raw_price) == price),
            "{click:?}"
        );
    }
}

/// One resting order is two handles: each side answers the hand on its own row
/// for the price, and never on the other side's.
#[test]
fn a_line_is_hovered_and_taken_on_the_row_of_the_side_under_the_hand() {
    let dir = ScratchDir::new("side-axis-hover");
    let (mut desk, mut account) = (Desk::default(), account(&dir));
    let placed = desk.place_resting(&mut account, Side::Buy, EntryKind::Limit, 97.0);
    assert_eq!(placed, Ok(true));
    for (tape, at, _) in [TRAIL, TAPE] {
        for (row_of, hit) in [(tape, true), (!tape, false)] {
            let hand = Point::new(at.x, Axis { tape: row_of }.y(97.0));
            let band = frame(hand, false, false).tag_band();
            let hover = (desk.gesture).hover_cursor(&account, hand, band, &Axis { tape });
            assert_eq!(hover.is_some(), hit, "tape {tape}, row {row_of}: hovered");
            let took = drive(&mut desk, &account, tape, frame(hand, false, true)).owned;
            assert_eq!(took, hit, "tape {tape}, row {row_of}: taken");
            desk.cancel_gesture();
        }
    }
}

#[test]
fn a_line_released_over_the_other_side_keeps_its_own_price() {
    for (from, to) in [(TRAIL, TAPE), (TAPE, TRAIL)] {
        let dir = ScratchDir::new("side-axis-line");
        let (mut desk, mut account) = (Desk::default(), account(&dir));
        let placed = desk.place_resting(&mut account, Side::Buy, EntryKind::Limit, 97.0);
        assert_eq!(placed, Ok(true));
        let line = Point::new(from.1.x, Axis { tape: from.0 }.y(97.0));
        // The travel that tells a pull from a click moves nothing.
        let hand = Point::new(to.1.x, to.1.y + CREATE_DECIDE_THRESHOLD_PX);
        drive(&mut desk, &account, from.0, frame(line, false, true));
        drive(&mut desk, &account, from.0, held(hand, true, false));
        let sent = drive(&mut desk, &account, from.0, held(hand, false, true)).command;
        assert!(
            matches!(sent, Some(ChartCommand::AmendOrder { price, .. })
                if price == Decimal::from(from.2)),
            "{sent:?}"
        );
    }
}

/// When the tape extends below the trail's bottom (`aim_area.bottom > chart.bottom`),
/// a line grabbed on the tape drags freely into and from the lower tape region.
#[test]
fn a_tape_line_drags_into_and_from_the_lower_tape_below_the_trail() {
    use super::geometry::Rect;
    let dir = ScratchDir::new("side-axis-lower-tape");
    let (mut desk, mut account) = (Desk::default(), account(&dir));
    // Tape axis: y = 200 - (price - 100) * 20 -> price 80 is at y = 600, price 75 is at y = 700.
    // Trail chart ends at y = 550; tape aim_area reaches y = 800.
    let placed = desk.place_resting(&mut account, Side::Buy, EntryKind::Limit, 80.0);
    assert_eq!(placed, Ok(true));
    let with_taller_tape = |mut f: ChartFrame| {
        f.chart = Rect {
            left: 0.0,
            top: 0.0,
            right: 800.0,
            bottom: 550.0,
        };
        f.aim_area = Rect {
            bottom: 800.0,
            ..f.chart
        };
        f
    };
    let start = Point::new(700.0, Axis { tape: true }.y(80.0));
    let end = Point::new(
        700.0,
        Axis { tape: true }.y(75.0) + CREATE_DECIDE_THRESHOLD_PX,
    );
    drive(
        &mut desk,
        &account,
        true,
        with_taller_tape(frame(start, false, true)),
    );
    drive(
        &mut desk,
        &account,
        true,
        with_taller_tape(held(end, true, false)),
    );
    let sent = drive(
        &mut desk,
        &account,
        true,
        with_taller_tape(held(end, false, true)),
    )
    .command;
    assert!(
        matches!(sent, Some(ChartCommand::AmendOrder { price, .. }) if price == Decimal::from(75)),
        "expected amend to 75 below trail bottom, got {sent:?}"
    );
}
