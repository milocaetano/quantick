//! The desk's rules, tested without a window.
//!
//! Moved here with the code they cover: the cmd aim's kind table, its
//! tokens and its layout, the capture hook's parse, and the geometry the
//! paint and the press share. The host's own tests still drive the whole
//! gesture through its window-typed input; these pin the rules underneath.

use crate::error::PaperError;
use quantick_engine::{Side, Trade};
use quantick_trading::{
    BracketTarget, Currency, EntryKind, InstrumentMoney, MoneySource, OrderId, Position,
    signed_points,
};
use rust_decimal::Decimal;

use super::cmd::{
    CMD_LABEL_CURSOR_GAP_PX, CMD_LABEL_WIDTH_PX, CMD_LINE_MIN_PX, CmdEntryKind, CmdModifier,
    CmdPreviewForce, CmdTradingSettings, cmd_preview_layout, resolve_cmd_kind,
};
use super::geometry::{
    Bounds, CHIP_CLEAR_PX, Point, TAG_HEIGHT_PX, clamp_tag_center, close_button_rect,
    dodged_chip_y, tag_band,
};
use super::gesture::{ArmedPlacement, ChartCommand, ChartFrame, CursorHint, Gesture, PaperDrag};
use super::leg_tag::{AimLeg, LegPaint, aim_leg_text, leg_tag_text};
use super::ruler::{RULER_MAX_NOTCHES, Ruler};
use super::ticket::{
    ENTRY_FACE_MAX_CHARS, Ticket, context_entries, entry_face, entry_label, offset_price,
    parse_offset,
};
use super::{Desk, HeldKeys, PriceAxis, StrategyEditor};
use crate::PaperAccount;
use crate::account::Leg;
use crate::format::{order_row_text, order_tag_text, rung_tag_text};
use crate::instruments::InstrumentBook;
use crate::order_strategies::{NEW_RUNG_TICKS, OrderStrategy, StrategyRow};
use crate::pnl::{PnlBook, PnlPrimary, PnlReader, PnlSettings};
use crate::scratch::ScratchDir;

mod aim_and_command_label;
mod armed_clicks_and_the_tape;
mod leg_tags_and_orders;
mod ruler_and_ticket;

// ----------------------------------------------------------------------
// The desk as a state machine, driven through plain values: no window,
// no toolkit, a straight-line price axis and a scratch account.
// ----------------------------------------------------------------------

/// Prices 80..120 over pixels 0..400, high at the top: the chart the host's
/// own tests draw, so y 250 is price 95 here as it is there.
pub(super) struct LinearAxis;

impl PriceAxis for LinearAxis {
    fn y(&self, price: f64) -> f32 {
        ((120.0 - price) / 40.0 * 400.0) as f32
    }

    fn price_at(&self, y: f32) -> f64 {
        120.0 - f64::from(y) / 400.0 * 40.0
    }

    fn is_inverted(&self) -> bool {
        false
    }
}

pub(super) fn print(agg_id: u64, price: i64) -> Trade {
    Trade {
        agg_id,
        timestamp_ms: i64::try_from(agg_id).expect("small test ids") * 1000,
        price: Decimal::from(price),
        quantity: Decimal::ONE,
        side: Side::Buy,
    }
}

/// An account marked at 100, in a folder of its own.
pub(super) fn marked_account(dir: &ScratchDir) -> PaperAccount {
    let mut account = PaperAccount::with_trades_dir(dir.path().to_path_buf());
    account.set_symbol("DESKX");
    account.seed(&print(0, 100));
    account
}

pub(super) fn chart() -> Bounds {
    Bounds::from_min_max(Point::new(0.0, 0.0), Point::new(800.0, 400.0))
}

/// One frame with the pointer at `pointer`, Shift held when `aiming`.
pub(super) fn frame(pointer: Point, aiming: bool, pressed: bool) -> ChartFrame {
    ChartFrame {
        pane: 0,
        chart: chart(),
        aim_area: chart(),
        pointer: Some(pointer),
        primary_pressed: pressed,
        primary_down: false,
        primary_released: false,
        keys: HeldKeys {
            shift: aiming,
            ..HeldKeys::default()
        },
        canvas_claimed: false,
        on_chrome: false,
        scroll_y: 0.0,
        middle_pressed: false,
        layer_visible: true,
    }
}

/// Candles left of 600, the tape lane from 600 to 800: the tape-beside-
/// candles layout, with the pointer at `pointer`.
fn beside_tape(pointer: Point, aiming: bool, pressed: bool) -> ChartFrame {
    ChartFrame {
        chart: Bounds::from_min_max(Point::new(0.0, 0.0), Point::new(600.0, 400.0)),
        ..frame(pointer, aiming, pressed)
    }
}

/// Tape only: the lane is the plot and the candles' band has no width.
fn tape_only(pointer: Point, aiming: bool, pressed: bool) -> ChartFrame {
    ChartFrame {
        chart: Bounds::from_min_max(Point::new(0.0, 0.0), Point::new(0.0, 400.0)),
        ..frame(pointer, aiming, pressed)
    }
}

/// Rest two buy limits under the 100 mark, through the same command a
/// press carries, and answer their ids in the order they were placed.
fn rest_two_limits(desk: &mut Desk, account: &mut PaperAccount) -> (OrderId, OrderId) {
    for raw_price in [95.0, 90.0] {
        desk.carry_out(
            account,
            ChartCommand::PlaceResting {
                side: Side::Buy,
                kind: EntryKind::Limit,
                raw_price,
            },
        )
        .expect("the default ticket has no offsets to refuse");
    }
    let ids: Vec<OrderId> = account.working_orders().iter().map(|o| o.id).collect();
    assert_eq!(ids.len(), 2, "both limits rest");
    (ids[0], ids[1])
}

/// WIN's money, a point at 0.20 BRL, read with money leading.
fn win_reader_parts() -> (InstrumentBook, PnlSettings) {
    let declared: InstrumentBook = [(
        "WINV26".to_owned(),
        InstrumentMoney {
            point_value: Decimal::new(20, 2),
            size_step: Decimal::ONE,
            min_size: Decimal::ONE,
            max_size: None,
            currency: Currency::new("BRL").expect("BRL"),
            source: MoneySource::Declared,
        },
    )]
    .into_iter()
    .collect();
    let settings = PnlSettings {
        chosen: Some(PnlPrimary::Money),
        ..PnlSettings::default()
    };
    (declared, settings)
}

/// A frame where the primary button is held at `pointer`, or let go there.
pub(super) fn held(pointer: Point, down: bool, released: bool) -> ChartFrame {
    ChartFrame {
        primary_down: down,
        primary_released: released,
        ..frame(pointer, false, false)
    }
}

/// Delete asks first and names what it asks about: only a confirmed answer
/// removes it, and another strategy opened or shifted into its slot drops it.
#[test]
fn a_strategy_delete_waits_for_its_answer() {
    let mut kept = vec![OrderStrategy::starter(0), OrderStrategy::starter(1)];
    let mut editor = StrategyEditor::default();
    editor.added(kept.len());
    editor.ask_delete(&kept);
    assert_eq!(editor.asking_delete(&kept), Some("Strategy 2"));
    assert_eq!(
        editor.answer_delete(false, &kept),
        None,
        "Keep removes nothing"
    );
    editor.ask_delete(&kept);
    editor.editing = Some(0);
    assert_eq!(editor.asking_delete(&kept), None);
    editor.ask_delete(&kept);
    kept.remove(0);
    assert_eq!(editor.answer_delete(true, &kept), None, "the list shifted");
    editor.ask_delete(&kept);
    assert_eq!(editor.answer_delete(true, &kept), Some(0));
}
