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

/// The stated kind wins where both are conceivable to a trader but only
/// one can rest — which is every price except the mark.
///
/// The pairing to read here is the second and third assertion: at 95,
/// with the market at 100, `Auto` yields a limit. Ask for a stop at that
/// same price and the aim stands down instead of handing you the limit.
/// That is the whole feature: the click that lands is the order you came
/// to place, or no click at all.
#[test]
fn a_stated_entry_kind_is_honoured_or_the_aim_stands_down() {
    let mark = Decimal::from(100);
    let below = Decimal::from(95);
    let above = Decimal::from(105);

    // Auto reads the market, exactly as it always has.
    assert_eq!(
        resolve_cmd_kind(CmdEntryKind::Auto, Side::Buy, below, mark),
        Some(EntryKind::Limit),
        "a buy below the market waits at a limit"
    );
    assert_eq!(
        resolve_cmd_kind(CmdEntryKind::Auto, Side::Buy, above, mark),
        Some(EntryKind::Stop),
        "and above it stops in"
    );

    // A stated kind takes the price where it is valid...
    assert_eq!(
        resolve_cmd_kind(CmdEntryKind::Limit, Side::Buy, below, mark),
        Some(EntryKind::Limit)
    );
    assert_eq!(
        resolve_cmd_kind(CmdEntryKind::Stop, Side::Buy, above, mark),
        Some(EntryKind::Stop)
    );

    // ...and stands the aim down where it is not, rather than silently
    // placing the other kind. A trader who came to buy a pullback must
    // never be handed a breakout stop.
    assert_eq!(
        resolve_cmd_kind(CmdEntryKind::Stop, Side::Buy, below, mark),
        None,
        "a buy stop cannot arm below the market, so nothing is offered"
    );
    assert_eq!(
        resolve_cmd_kind(CmdEntryKind::Limit, Side::Buy, above, mark),
        None,
        "and a buy limit above it would fill at once"
    );

    // A sell mirrors, on every choice.
    assert_eq!(
        resolve_cmd_kind(CmdEntryKind::Limit, Side::Sell, above, mark),
        Some(EntryKind::Limit)
    );
    assert_eq!(
        resolve_cmd_kind(CmdEntryKind::Stop, Side::Sell, below, mark),
        Some(EntryKind::Stop)
    );
    assert_eq!(
        resolve_cmd_kind(CmdEntryKind::Limit, Side::Sell, below, mark),
        None
    );

    // On the mark nothing rests, whatever was asked for: a resting order
    // there fills on the next print, which is a market order wearing the
    // wrong name.
    for choice in CmdEntryKind::ALL {
        assert_eq!(
            resolve_cmd_kind(choice, Side::Buy, mark, mark),
            None,
            "{choice:?} rests nothing on the mark"
        );
    }
}

/// The choice survives a restart, and an unknown token in a
/// hand-edited sidecar falls back rather than refusing to open.
#[test]
fn the_entry_kind_choice_is_remembered_and_unknown_tokens_fall_back() {
    let state = crate::state::PaperState {
        cmd_entry_kind: Some("stop".to_owned()),
        ..Default::default()
    };
    assert_eq!(
        CmdTradingSettings::from_state(&state).kind,
        CmdEntryKind::Stop
    );

    let state = crate::state::PaperState {
        cmd_entry_kind: Some("teleport".to_owned()),
        ..Default::default()
    };
    assert_eq!(
        CmdTradingSettings::from_state(&state).kind,
        CmdEntryKind::Auto,
        "a token this build does not know is the default, not a crash"
    );
}

/// The aim label rides the pointer instead of parking at the right
/// edge — the whole point of the change — while the dashed line still
/// reaches the axis, so label and price chip stay one statement.
#[test]
fn the_cmd_label_follows_the_pointer_and_the_line_reaches_the_axis() {
    let band = Bounds::from_min_max(Point::new(0.0, 0.0), Point::new(800.0, 400.0));
    let mut previous: Option<f32> = None;
    for x in [200.0_f32, 400.0, 600.0] {
        let (start, end, label) = cmd_preview_layout(band, band.right(), Point::new(x, 250.0));
        assert_eq!(end.x, 800.0, "the line always reaches the axis");
        assert_eq!(start.x, x, "the line starts under the cursor");
        assert_eq!(
            label.right(),
            x - CMD_LABEL_CURSOR_GAP_PX,
            "the label rides a fixed gap off the pointer"
        );
        assert_eq!(label.width(), CMD_LABEL_WIDTH_PX);
        assert_eq!(label.center().y, 250.0);
        assert!(
            !label.contains(Point::new(x, 250.0)),
            "never under the cursor it belongs to"
        );
        if let Some(previous) = previous {
            assert!(label.left() > previous, "moving right moves the label");
        }
        previous = Some(label.left());
    }
}

/// The tape lane is not a wall. Its divider ends the *band* — where a
/// press can still land — and the label stops there with it, but the
/// line carries on to the axis, because a gap across the widest lane on
/// the chart is exactly where a trader loses the order.
#[test]
fn the_aim_line_crosses_the_live_lane_to_the_axis() {
    // A chart 1000 wide whose live tape lane opens at 700: the band the
    // aim lays out against stops at the divider, the gutter does not.
    let band = Bounds::from_min_max(Point::new(0.0, 0.0), Point::new(700.0, 400.0));
    let axis_x = 1000.0;
    let (start, end, label) = cmd_preview_layout(band, axis_x, Point::new(400.0, 250.0));
    assert_eq!(
        end.x, axis_x,
        "the line spans the lane instead of stopping at its divider"
    );
    assert!(
        end.x > band.right(),
        "and it is the lane it crosses, not the plot it started in"
    );
    assert_eq!(start.x, 400.0, "it still starts under the cursor");
    assert!(
        label.right() <= band.right(),
        "the label stays inside the band a press can reach: {label:?}"
    );
}

/// A pane with no live lane hands the same x twice, and the line must
/// not double back on itself.
#[test]
fn the_aim_line_ends_at_the_axis_with_no_lane_open() {
    let band = Bounds::from_min_max(Point::new(0.0, 0.0), Point::new(800.0, 400.0));
    let (_, end, _) = cmd_preview_layout(band, 800.0, Point::new(400.0, 250.0));
    assert_eq!(end.x, 800.0, "band right and axis coincide");
    // A gutter reported left of the plot (a pane mid-resize) must never
    // shorten the line to a stub pointing the wrong way.
    let (start, end, _) = cmd_preview_layout(band, 10.0, Point::new(400.0, 250.0));
    assert!(end.x >= start.x, "never a line running backwards");
}

/// The two edges: near the left one the label flips to the pointer's
/// right rather than leaving the band, and near the right one the line
/// starts further left so there is still a line to read.
#[test]
fn the_cmd_layout_clamps_at_both_edges_of_the_band() {
    let band = Bounds::from_min_max(Point::new(0.0, 0.0), Point::new(800.0, 400.0));

    let pointer = Point::new(20.0, 250.0);
    let (_, _, label) = cmd_preview_layout(band, band.right(), pointer);
    assert!(label.left() >= band.left(), "never off the left edge");
    assert_eq!(
        label.left(),
        pointer.x + CMD_LABEL_CURSOR_GAP_PX,
        "no room on the left, so it flips right"
    );
    assert!(!label.contains(pointer), "still clear of the cursor");

    let pointer = Point::new(780.0, 250.0);
    let (start, end, label) = cmd_preview_layout(band, band.right(), pointer);
    assert!(label.right() <= band.right(), "never off the right edge");
    assert_eq!(
        end.x - start.x,
        CMD_LINE_MIN_PX,
        "close to the axis the line starts further left"
    );
    assert!(!label.contains(pointer), "still clear of the cursor");

    // A band narrower than the label plus its gap cannot hold both; it
    // parks at the left edge rather than running off-plot to the left.
    let sliver = Bounds::from_min_max(Point::new(0.0, 0.0), Point::new(100.0, 400.0));
    let (start, _, label) = cmd_preview_layout(sliver, sliver.right(), Point::new(50.0, 250.0));
    assert_eq!(label.left(), sliver.left(), "a sliver parks at its edge");
    assert_eq!(start.x, sliver.left(), "and the line spans what there is");
}

/// The capture hook: a side, and optionally where along the band to
/// park the hand the run does not have.
#[test]
fn the_cmd_preview_hook_parses_a_side_and_an_optional_x() {
    assert_eq!(
        CmdPreviewForce::parse("buy"),
        Some(CmdPreviewForce {
            side: Side::Buy,
            x_fraction: None
        })
    );
    assert_eq!(
        CmdPreviewForce::parse("SELL@0.15"),
        Some(CmdPreviewForce {
            side: Side::Sell,
            x_fraction: Some(0.15)
        })
    );
    assert_eq!(
        CmdPreviewForce::parse("buy@9"),
        Some(CmdPreviewForce {
            side: Side::Buy,
            x_fraction: Some(1.0)
        }),
        "out of range clamps into the band"
    );
    for bad in [
        "buy@left", "buy@nan", "buy@NaN", "buy@inf", "buy@", "buy@0,15",
    ] {
        assert_eq!(
            CmdPreviewForce::parse(bad),
            Some(CmdPreviewForce {
                side: Side::Buy,
                x_fraction: None
            }),
            "a bad fraction still paints, mid-band: {bad}"
        );
    }
    assert_eq!(CmdPreviewForce::parse("hold"), None);
}

#[test]
fn cmd_modifier_tokens_round_trip_and_state_defaults_fill_gaps() {
    for modifier in CmdModifier::ALL {
        assert_eq!(CmdModifier::parse(modifier.as_str()), Some(modifier));
    }
    assert_eq!(CmdModifier::parse("hyper"), None);
    let state = crate::state::PaperState {
        cmd_trading_enabled: Some(false),
        cmd_buy_modifier: Some("alt".to_owned()),
        cmd_sell_modifier: Some("hyper".to_owned()),
        ..Default::default()
    };
    let settings = CmdTradingSettings::from_state(&state);
    assert!(!settings.enabled);
    assert_eq!(settings.buy, CmdModifier::Alt);
    assert_eq!(
        settings.sell,
        CmdModifier::Alt,
        "an unknown token falls back to the default"
    );
}

/// The chip dodge: lines keep their price, chips clear the last-price
/// row by the minimum, and the fill-moment tie steps down.
#[test]
fn paper_chips_dodge_the_last_price_chip_never_the_line() {
    // No reservation, or far enough away: the chip stays at its line.
    assert_eq!(dodged_chip_y(100.0, None, 0.0, 400.0), 100.0);
    assert_eq!(dodged_chip_y(100.0, Some(200.0), 0.0, 400.0), 100.0);
    // Inside the band: pushed just clear, towards its own side.
    assert_eq!(
        dodged_chip_y(210.0, Some(200.0), 0.0, 400.0),
        200.0 + CHIP_CLEAR_PX
    );
    assert_eq!(
        dodged_chip_y(190.0, Some(200.0), 0.0, 400.0),
        200.0 - CHIP_CLEAR_PX
    );
    // The fill moment: entry == last price, and the chip steps down.
    assert_eq!(
        dodged_chip_y(200.0, Some(200.0), 0.0, 400.0),
        200.0 + CHIP_CLEAR_PX
    );
    // Never dodged out of the pane.
    assert_eq!(dodged_chip_y(398.0, Some(399.0), 0.0, 400.0), 383.0);
}

/// A band too short to hold a tag is reachable — `split_panes` carves
/// the indicator strips out of the plot with no floor of its own — and
/// `f32::clamp` panics rather than saturating once its bounds cross.
/// Every tag, every ✕ hit-test and the aim's own layout run through
/// this, so the panic would take a live session down.
#[test]
fn a_band_too_short_for_a_tag_centres_it_instead_of_panicking() {
    // Shorter than a tag, and flat: the two cases that cross the bounds.
    assert_eq!(clamp_tag_center(5.0, 0.0, 10.0), 5.0);
    assert_eq!(clamp_tag_center(99.0, 40.0, 40.0), 40.0);
    assert_eq!(clamp_tag_center(-99.0, 0.0, TAG_HEIGHT_PX), 10.0);
    // And with room, it still clamps exactly as before.
    assert_eq!(clamp_tag_center(0.0, 0.0, 400.0), 10.0);
    assert_eq!(clamp_tag_center(400.0, 0.0, 400.0), 390.0);
    assert_eq!(clamp_tag_center(200.0, 0.0, 400.0), 200.0);
    // And the aim's layout lays out in it rather than panicking.
    let sliver = Bounds::from_min_max(Point::new(0.0, 0.0), Point::new(800.0, 12.0));
    let _ = cmd_preview_layout(sliver, sliver.right(), Point::new(400.0, 6.0));
}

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

/// A held key aims at the pointer's price, and the press asks for exactly
/// what the aim showed: the decision and the command come out of the desk
/// as values, before any window or venue is involved.
#[test]
fn a_held_key_aims_and_the_press_asks_to_rest_there() {
    let dir = ScratchDir::new("desk-aim");
    let account = marked_account(&dir);
    let mut desk = Desk::default();
    let at = Point::new(400.0, 250.0);

    let idle = desk.handle_input(&account, &frame(at, true, false), Some(&LinearAxis));
    assert!(!idle.owned, "an aim alone owns no gesture");
    assert_eq!(idle.command, None);
    let preview = desk.gesture.cmd_preview.expect("Shift over the chart aims");
    assert_eq!(
        (preview.side, preview.kind, preview.price),
        (Side::Buy, EntryKind::Limit, Decimal::from(95))
    );
    assert_eq!(preview.pointer, at, "the aim is the hand, whole");

    let pressed = desk.handle_input(&account, &frame(at, true, true), Some(&LinearAxis));
    assert!(pressed.owned);
    assert_eq!(
        pressed.command,
        Some(ChartCommand::PlaceResting {
            side: Side::Buy,
            kind: EntryKind::Limit,
            raw_price: 95.0,
        })
    );
}

/// Tape only: the lane is the whole plot, so the candles' band has no width
/// and the lines keep it, but the aim lives across the aim area and its
/// press rests where the hand is. Outside the aim area there is no aim.
#[test]
fn the_aim_lives_across_the_aim_area_where_the_band_has_no_width() {
    let dir = ScratchDir::new("desk-aim-tape");
    let account = marked_account(&dir);
    let mut desk = Desk::default();
    let at = Point::new(400.0, 250.0);

    let pressed = desk.handle_input(&account, &tape_only(at, true, true), Some(&LinearAxis));
    assert_eq!(
        pressed.command,
        Some(ChartCommand::PlaceResting {
            side: Side::Buy,
            kind: EntryKind::Limit,
            raw_price: 95.0,
        }),
        "the press rests at the pointer's price over the tape"
    );

    let outside = Point::new(900.0, 250.0);
    desk.handle_input(
        &account,
        &tape_only(outside, true, false),
        Some(&LinearAxis),
    );
    assert_eq!(desk.gesture.cmd_preview, None, "past the aim area, no aim");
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

/// An armed ticket's click rests over the tape lane as the aim's press
/// does: beside the candles and in tape only, both ways of resting an
/// order agree on where a click lands.
#[test]
fn an_armed_click_places_over_the_tape_lane() {
    let dir = ScratchDir::new("desk-armed-tape");
    let account = marked_account(&dir);
    let armed = ArmedPlacement {
        side: Side::Sell,
        kind: EntryKind::Limit,
    };
    for (layout, at) in [
        ("beside", beside_tape(Point::new(700.0, 50.0), false, true)),
        ("only", tape_only(Point::new(400.0, 50.0), false, true)),
    ] {
        let mut desk = Desk {
            armed: Some(armed),
            ..Desk::default()
        };
        let outcome = desk.handle_input(&account, &at, Some(&LinearAxis));
        assert_eq!(
            outcome.command,
            Some(ChartCommand::PlaceArmed {
                armed,
                raw_price: 115.0,
            }),
            "{layout}: the armed click rests at the tape's price"
        );
    }
}

/// Near an order line over the tape lane the aim stands down, and the
/// press grabs the line there instead, with the cursor saying so: no dead
/// band between the two.
#[test]
fn an_order_line_is_grabbed_over_the_tape_lane() {
    let dir = ScratchDir::new("desk-grab-tape");
    let mut account = marked_account(&dir);
    let mut desk = Desk::default();
    let (first, _) = rest_two_limits(&mut desk, &mut account);
    let on_line = Point::new(700.0, LinearAxis.y(95.0));

    desk.handle_input(
        &account,
        &beside_tape(on_line, true, false),
        Some(&LinearAxis),
    );
    assert_eq!(desk.gesture.cmd_preview, None, "the line holds the pixel");
    let band = beside_tape(on_line, false, false).tag_band();
    assert_eq!(
        desk.gesture
            .hover_cursor(&account, on_line, band, &LinearAxis),
        Some(CursorHint::ResizeVertical),
        "the cursor offers the drag over the lane"
    );

    let outcome = desk.handle_input(
        &account,
        &beside_tape(on_line, false, true),
        Some(&LinearAxis),
    );
    assert!(outcome.owned, "the press is the line's");
    assert_eq!(desk.gesture.drag, PaperDrag::Order(first));
}

/// Tape only leaves the candles no width, so the tags anchor to the whole
/// plot instead of hanging off its left edge, and the ✕ the paint puts
/// there is the one the press finds. With room, the candles keep them.
#[test]
fn tape_only_anchors_the_tags_inside_the_plot() {
    let plot = chart();
    let candles = Bounds::from_min_max(Point::new(0.0, 0.0), Point::new(600.0, 400.0));
    assert_eq!(tag_band(candles, plot), candles, "candles keep their tags");
    assert_eq!(tape_only(Point::default(), false, false).tag_band(), plot);

    let dir = ScratchDir::new("desk-tags-tape");
    let mut account = marked_account(&dir);
    let mut desk = Desk::default();
    let (first, _) = rest_two_limits(&mut desk, &mut account);
    let y = LinearAxis.y(95.0);
    let cross = close_button_rect(plot.right(), clamp_tag_center(y, plot.top(), plot.bottom()));
    assert!(plot.contains(cross.center()), "the ✕ sits on the plot");

    let outcome = desk.handle_input(
        &account,
        &tape_only(cross.center(), false, true),
        Some(&LinearAxis),
    );
    assert_eq!(
        outcome.command,
        Some(ChartCommand::CancelOrder(first)),
        "the press finds the ✕ where it is painted"
    );
}

/// The capture hook's x is measured across the candles' band, so the
/// captures taken before the tape lane joined the aim still park the hand
/// where they did; only where that band has no width does the whole plot
/// stand in.
#[test]
fn a_forced_aim_measures_its_x_across_the_candles() {
    let dir = ScratchDir::new("desk-forced-x");
    let account = marked_account(&dir);
    let mut desk = Desk::default();
    desk.gesture.cmd_preview_force = CmdPreviewForce::parse("buy@0.5");
    let at = Point::new(10.0, 250.0);

    desk.handle_input(&account, &beside_tape(at, false, false), Some(&LinearAxis));
    let parked = desk.gesture.cmd_preview.expect("the hook aims").pointer;
    assert_eq!(parked.x, 300.0, "half the candles' band, not of the plot");

    desk.handle_input(&account, &tape_only(at, false, false), Some(&LinearAxis));
    let parked = desk.gesture.cmd_preview.expect("the hook aims").pointer;
    assert_eq!(parked.x, 400.0, "tape only: half the plot");
}

/// The capture hook's aim paints and never places, and a hidden layer
/// takes nothing at all.
#[test]
fn a_forced_aim_never_places_and_a_hidden_layer_owns_nothing() {
    let dir = ScratchDir::new("desk-forced");
    let account = marked_account(&dir);
    let mut desk = Desk::default();
    desk.gesture.cmd_preview_force = CmdPreviewForce::parse("buy");
    let at = Point::new(400.0, 250.0);

    let outcome = desk.handle_input(&account, &frame(at, false, true), Some(&LinearAxis));
    assert!(
        desk.gesture
            .cmd_preview
            .is_some_and(|preview| preview.forced)
    );
    assert_eq!(outcome.command, None, "a forced aim never places");

    let mut hidden = frame(at, true, true);
    hidden.layer_visible = false;
    let outcome = desk.handle_input(&account, &hidden, Some(&LinearAxis));
    assert!(!outcome.owned);
    assert_eq!(outcome.command, None);
    assert_eq!(
        desk.gesture.cmd_preview, None,
        "nothing aims on a hidden layer"
    );
}

/// The wheel walks the ruler only under a real aim, and the chart is told
/// the travel was spent.
#[test]
fn the_wheel_winds_the_ruler_only_under_a_real_aim() {
    let dir = ScratchDir::new("desk-ruler");
    let account = marked_account(&dir);
    let mut desk = Desk::default();
    let at = Point::new(400.0, 250.0);

    let mut rolled = frame(at, false, false);
    rolled.scroll_y = 40.0;
    desk.handle_input(&account, &rolled, Some(&LinearAxis));
    assert_eq!(desk.ruler.notches, 0, "no aim, no ruler");
    assert!(!desk.gesture.scroll_consumed, "the chart keeps its wheel");

    let mut aimed = frame(at, true, false);
    aimed.scroll_y = 40.0;
    desk.handle_input(&account, &aimed, Some(&LinearAxis));
    assert_eq!(desk.ruler.notches, 1);
    assert!(desk.gesture.scroll_consumed);
    assert!(desk.ruler.rolled);
    let preview = desk.gesture.cmd_preview.expect("still aiming");
    assert!(
        !preview.bracket.is_empty(),
        "the recomputed aim carries the ruler's pair"
    );

    let mut put_away = frame(at, true, false);
    put_away.middle_pressed = true;
    desk.handle_input(&account, &put_away, Some(&LinearAxis));
    assert_eq!(desk.ruler.notches, 0, "pressing the wheel puts it away");
}

/// An armed click asks to place at the clicked price, and Escape's first
/// layer is the armed entry, then the line in the hand.
#[test]
fn an_armed_click_asks_to_place_and_escape_peels_one_layer() {
    let dir = ScratchDir::new("desk-armed");
    let account = marked_account(&dir);
    let mut desk = Desk::default();
    let armed = ArmedPlacement {
        side: Side::Sell,
        kind: EntryKind::Limit,
    };
    desk.armed = Some(armed);
    let at = Point::new(400.0, 50.0);

    let outcome = desk.handle_input(&account, &frame(at, false, true), Some(&LinearAxis));
    assert_eq!(
        outcome.command,
        Some(ChartCommand::PlaceArmed {
            armed,
            raw_price: 115.0,
        })
    );
    assert!(desk.armed.is_some(), "disarming waits for the venue's yes");

    desk.gesture.drag = PaperDrag::Order(OrderId(7));
    desk.gesture.drag_price = Some(101.0);
    assert!(desk.cancel_gesture(), "the armed entry goes first");
    assert!(desk.armed.is_none());
    assert_eq!(desk.gesture.drag, PaperDrag::Order(OrderId(7)));
    assert!(desk.cancel_gesture(), "then the line in the hand");
    assert_eq!(desk.gesture.drag, PaperDrag::None);
    assert_eq!(desk.gesture.drag_price, None);
    assert!(!desk.cancel_gesture(), "and then nothing is left");
}

/// The armed click disarms only when the venue took the order: a refused
/// price and an unreadable offset both leave it armed for the next click,
/// and only the offset's complaint comes back for the host to show.
#[test]
fn an_armed_click_disarms_only_when_the_venue_takes_it() {
    let dir = ScratchDir::new("desk-armed-carry");
    let mut account = marked_account(&dir);
    let mut desk = Desk::default();
    let armed = ArmedPlacement {
        side: Side::Sell,
        kind: EntryKind::Limit,
    };
    desk.armed = Some(armed);

    // A sell limit under the market is not a resting order.
    let refused = desk.carry_out(
        &mut account,
        ChartCommand::PlaceArmed {
            armed,
            raw_price: 85.0,
        },
    );
    assert_eq!(refused, Ok(()), "a venue refusal is the account's toast");
    assert!(account.take_toast().is_some(), "the refusal is explained");
    assert!(account.working_orders().is_empty());
    assert_eq!(desk.armed, Some(armed), "refused, so still armed");

    // An offset that does not parse never reaches the venue.
    desk.ticket.stop_offset_text = "abc".to_owned();
    let unreadable = desk.carry_out(
        &mut account,
        ChartCommand::PlaceArmed {
            armed,
            raw_price: 115.0,
        },
    );
    assert_eq!(
        unreadable,
        Err(PaperError::invalid(
            "SIM: the stop offset must be a positive number of points - got `abc`"
        ))
    );
    assert!(account.working_orders().is_empty());
    assert_eq!(desk.armed, Some(armed), "unreadable, so still armed");

    // Taken: one order rests, and the click is spent.
    desk.ticket.stop_offset_text.clear();
    let taken = desk.carry_out(
        &mut account,
        ChartCommand::PlaceArmed {
            armed,
            raw_price: 115.0,
        },
    );
    assert_eq!(taken, Ok(()));
    assert_eq!(account.working_orders().len(), 1);
    assert_eq!(desk.armed, None, "taken, so disarmed");
}

/// The notch is the device's: learned from the smallest roll, never
/// assumed, and bounded at both ends.
#[test]
fn the_ruler_learns_its_notch_and_stays_in_range() {
    for notch in [13.0_f32, 40.0, 120.0] {
        let mut ruler = Ruler::default();
        ruler.step(notch);
        assert_eq!(ruler.notches, 1, "one roll of {notch} px is one notch");
        ruler.step(notch * 3.0);
        assert_eq!(ruler.notches, 4);
        ruler.step(-notch * 9.0);
        assert_eq!(ruler.notches, 0, "never below zero");
    }
    let mut ruler = Ruler::default();
    ruler.step(0.5);
    assert_eq!(ruler.notches, 0, "jitter under the floor is not a notch");
    assert!(!ruler.notch_px.is_finite(), "and teaches nothing");
    assert_eq!(ruler.set_ticks(RULER_MAX_NOTCHES + 50), RULER_MAX_NOTCHES);
    assert!(ruler.clear(), "a standing ruler clears");
    assert!(!ruler.clear(), "and a cleared one says so");
}

/// The pair sits the same distance either side, mirrors for a sell, and
/// stands down rather than pricing a stop through zero.
#[test]
fn the_ruler_projects_a_symmetric_pair() {
    let mut ruler = Ruler::default();
    let price = Decimal::from(100);
    let step = Decimal::from(2);
    assert_eq!(
        ruler.levels(Side::Buy, price, step),
        (None, None),
        "off at zero"
    );
    ruler.set_ticks(3);
    assert_eq!(
        ruler.levels(Side::Buy, price, step),
        (Some(Decimal::from(94)), Some(Decimal::from(106)))
    );
    assert_eq!(
        ruler.levels(Side::Sell, price, step),
        (Some(Decimal::from(106)), Some(Decimal::from(94)))
    );
    assert_eq!(
        ruler.levels(Side::Buy, Decimal::from(5), step),
        (None, None),
        "a stop through zero is no stop"
    );
}

/// A typed step is the trader's, per symbol; a switch forgets the
/// distance but not the first symbol's arrival.
#[test]
fn a_typed_step_is_kept_per_symbol_and_a_switch_resets_the_distance() {
    let mut ruler = Ruler::default();
    let derived = Decimal::new(25, 2);
    ruler.set_step("WIN", Some(Decimal::from(5)));
    assert_eq!(ruler.step_for("WIN", derived), Decimal::from(5));
    assert_eq!(
        ruler.step_for("BTC", derived),
        derived,
        "unnamed follows the instrument"
    );
    ruler.set_step("WIN", Some(Decimal::ZERO));
    assert_eq!(ruler.step_for("WIN", derived), derived, "zero clears it");

    ruler.set_step("WIN", Some(Decimal::from(5)));
    ruler.set_ticks(4);
    ruler.follow_symbol("WIN", true);
    assert_eq!(ruler.notches, 4, "arriving is not a switch");
    assert_eq!(ruler.step_text, "5");
    ruler.follow_symbol("BTC", false);
    assert_eq!(ruler.notches, 0, "a switch puts the ruler away");
    assert_eq!(ruler.step_text, "", "and shows the new symbol's own step");
}

/// The ticket's boxes, read: offsets are positive or empty, a bad one is
/// named in the complaint, and the stepper never goes under the floor.
#[test]
fn the_ticket_reads_its_boxes() {
    assert_eq!(parse_offset("  "), Ok(None));
    assert_eq!(parse_offset(" 2.5 "), Ok(Some(Decimal::new(25, 1))));
    assert_eq!(parse_offset("-1"), Err(PaperError::invalid("-1")));

    let mut ticket = Ticket {
        stop_offset_text: "x".to_owned(),
        ..Ticket::default()
    };
    assert_eq!(
        ticket.parse_bracket(Side::Buy, Decimal::from(100)),
        Err(PaperError::invalid(
            "the stop offset must be a positive number of points - got `x`"
        ))
    );
    ticket.stop_offset_text = "2".to_owned();
    ticket.profit_offset_text = "4".to_owned();
    let bracket = ticket
        .parse_bracket(Side::Buy, Decimal::from(100))
        .expect("both offsets read");
    assert_eq!(bracket.stop_loss(), Some(Decimal::from(98)));
    assert_eq!(bracket.take_profit(), Some(Decimal::from(104)));

    ticket.qty_text = "0".to_owned();
    assert!(ticket.form().quantity.is_err(), "zero is not a size");
    assert_eq!(ticket.quantity_preview(), None);
    ticket.step_quantity(Decimal::ONE, Decimal::ONE, Decimal::ONE);
    assert_eq!(
        ticket.qty_text, "2",
        "an unreadable size steps from the floor"
    );
    ticket.step_quantity(-Decimal::TEN, Decimal::ONE, Decimal::ONE);
    assert_eq!(ticket.qty_text, "2", "and never under it");
}

/// The entry button says what the press does to the open position.
#[test]
fn the_entry_label_discloses_close_add_and_reverse() {
    let long = Position {
        side: Side::Buy,
        quantity: Decimal::from(2),
        avg_price: Decimal::from(100),
        opened_ms: 0,
        opened_agg_id: 0,
        low_price: Decimal::from(100),
        high_price: Decimal::from(100),
        stop_loss: None,
        take_profit: None,
        origin: None,
    };
    assert_eq!(entry_label(Side::Sell, None, Some(&long)), "SELL");
    assert_eq!(entry_label(Side::Buy, Some(Decimal::ONE), None), "BUY 1");
    assert_eq!(
        entry_label(Side::Buy, Some(Decimal::ONE), Some(&long)),
        "BUY 1 (adds to 3)"
    );
    assert_eq!(
        entry_label(Side::Sell, Some(Decimal::ONE), Some(&long)),
        "SELL 1 (closes 1 of 2)"
    );
    assert_eq!(
        entry_label(Side::Sell, Some(Decimal::from(2)), Some(&long)),
        "SELL 2 (closes)"
    );
    assert_eq!(
        entry_label(Side::Sell, Some(Decimal::from(5)), Some(&long)),
        "SELL 5 (reverses to short 3)"
    );
    assert_eq!(
        offset_price(&long, Decimal::from(3), true),
        Decimal::from(97)
    );
    assert_eq!(
        offset_price(&long, Decimal::from(3), false),
        Decimal::from(103)
    );
}

/// The fixed-width face names side and size only, whatever the position,
/// and a size too long for the face is cut visibly, never silently.
#[test]
fn the_entry_face_is_side_and_size_only_and_capped() {
    assert_eq!(entry_face(Side::Buy, Some(Decimal::from(5))), "BUY 5");
    assert_eq!(entry_face(Side::Sell, None), "SELL");
    assert_eq!(entry_face(Side::Sell, Some(Decimal::from(999))), "SELL 999");
    // A crypto size keeps the digits the display keeps.
    assert_eq!(
        entry_face(Side::Sell, Some(Decimal::new(123, 5))),
        "SELL 0.0012"
    );
    // Too long with the side word: the word goes, never a digit.
    assert_eq!(
        entry_face(Side::Sell, Some(Decimal::from(12_345_678))),
        "12345678"
    );
    // Too long even alone: no partial number at all.
    assert_eq!(
        entry_face(Side::Buy, Some(Decimal::from(123_456_789_012_i64))),
        "BUY …"
    );
    for qty in [Decimal::new(123, 5), Decimal::from(12_345_678)] {
        for side in [Side::Buy, Side::Sell] {
            assert!(entry_face(side, Some(qty)).chars().count() <= ENTRY_FACE_MAX_CHARS);
        }
    }
}

/// The TRADE group's words come from one read: faces without disclosure,
/// the disclosure in the hover and the full label for the menu, and the
/// lock reason honest about which lock it is.
#[test]
fn the_trade_bar_says_why_it_is_locked_and_keeps_faces_short() {
    let dir = ScratchDir::new("desk-trade-bar");
    let desk = Desk::default();
    let mut account = PaperAccount::with_trades_dir(dir.path().to_path_buf());
    account.set_symbol("DESKX");
    let bar = desk.trade_bar(&account, "Shift+R");
    assert_eq!(bar.blocked.as_deref(), Some(super::NO_MARKET_YET));
    assert!(bar.close.is_none());
    assert!(bar.reverse_hover.ends_with("· Shift+R"));

    account.seed(&print(0, 100));
    account.place_intent(quantick_trading::OrderIntent::market(
        Side::Buy,
        Decimal::from(2),
    ));
    account.on_trade(&print(1, 100));
    let bar = desk.trade_bar(&account, "Shift+R");
    assert_eq!(bar.blocked, None);
    assert_eq!(bar.sell.face, "SELL 1");
    assert_eq!(bar.sell.label, "SELL 1 (closes 1 of 2)");
    assert!(bar.sell.hover.starts_with("SELL 1 (closes 1 of 2)\n"));
    assert_eq!(bar.close.as_deref(), Some("Close 2 LONG"));

    // The lock: one contract stopped 99 points out risks 19.80 BRL against
    // a 1 BRL budget, so the floor itself is over it.
    let mut book = crate::risk_sizing::InstrumentBook::new();
    book.insert(
        "DESKX".to_owned(),
        quantick_trading::InstrumentMoney {
            point_value: Decimal::new(20, 2),
            size_step: Decimal::ONE,
            min_size: Decimal::ONE,
            max_size: None,
            currency: quantick_trading::Currency::new("BRL").expect("BRL"),
            source: quantick_trading::MoneySource::Declared,
        },
    );
    account.set_instrument_money(book);
    let mut risk = account.risk_settings().clone();
    risk.lock = true;
    risk.basis = crate::risk_sizing::RiskBasis::Amount;
    risk.amount = Decimal::from(1);
    account.set_risk_settings(risk);
    let mut desk = desk;
    desk.ticket.stop_offset_text = "99".to_owned();
    let bar = desk.trade_bar(&account, "Shift+R");
    let reason = bar.blocked.expect("the lock blocks");
    assert!(reason.starts_with("the risk lock is on"), "{reason}");
    assert!(!reason.contains("first print"), "{reason}");
}

/// The editor opens on the armed strategy, follows the list through an
/// add and a delete, and saves once, on close.
#[test]
fn the_strategy_editor_follows_the_list_and_saves_on_close() {
    let mut editor = StrategyEditor::default();
    editor.open_on(None, 0);
    assert!(editor.open);
    assert_eq!(editor.editing, None, "an empty list opens on nothing");
    editor.added(1);
    assert_eq!(editor.editing, Some(0));
    editor.open_on(Some(2), 3);
    assert_eq!(editor.editing, Some(2), "it opens on the armed one");
    editor.removed(2, 2);
    assert_eq!(editor.editing, Some(1), "a delete lands on the last left");
    editor.removed(0, 0);
    assert_eq!(editor.editing, None);
    editor.settle_editing(Some(1), 2);
    assert_eq!(
        editor.editing,
        Some(1),
        "a blank pane opens on the armed one"
    );
    assert!(editor.close(), "the edits reach disk once");
    assert!(!editor.close(), "and only once");
    assert!(!editor.open);
}

/// A new strategy is one whole rung; a new row takes what is left, or
/// halves the last rather than arriving broken.
#[test]
fn a_new_row_takes_what_is_left_or_halves_the_last() {
    let mut strategy = OrderStrategy::starter(2);
    assert_eq!(strategy.name, "Strategy 3");
    assert_eq!(
        strategy.summary(),
        format!("100% +{NEW_RUNG_TICKS}/-{NEW_RUNG_TICKS}")
    );
    strategy.push_row();
    assert_eq!(strategy.rows[0].share_percent, Decimal::from(50));
    assert_eq!(strategy.rows[1].share_percent, Decimal::from(50));
    assert!(strategy.validate().is_ok(), "still a whole position");

    strategy.rows = vec![StrategyRow {
        share_percent: Decimal::from(60),
        gain_ticks: None,
        loss_ticks: Some(5),
    }];
    strategy.push_row();
    assert_eq!(
        strategy.rows[1].share_percent,
        Decimal::from(40),
        "what is left"
    );
    assert_eq!(strategy.summary(), "60% runs/-5 · 40% +20/-20");
}

/// A leg's tag: the pill at rest, the whole statement open, the R:R while
/// dragging, and the order's id while it has not filled.
#[test]
fn a_leg_tag_says_what_it_is_and_what_it_is_worth() {
    let mut paint = LegPaint {
        owner: BracketTarget::Position,
        owner_ref: None,
        leg: Leg::StopLoss,
        side: Side::Buy,
        reference: Decimal::from(100),
        quantity: Decimal::ONE,
        level: Some(Decimal::from(95)),
        other_level: Some(Decimal::from(110)),
        pending: false,
    };
    let stop = Decimal::from(95);
    let pnl = PnlReader::plain().of("WIN$N");
    assert_eq!(
        leg_tag_text(&paint, stop, false, false, pnl),
        "SL -5 pts × 1"
    );
    assert_eq!(
        leg_tag_text(&paint, stop, true, false, pnl),
        "SL -5 pts × 1"
    );
    assert_eq!(
        leg_tag_text(&paint, stop, true, true, pnl),
        "SL -5 pts × 1 · R:R 2"
    );
    paint.owner = BracketTarget::Order(OrderId(3));
    paint.pending = true;
    assert_eq!(
        leg_tag_text(&paint, stop, false, false, pnl),
        "#3 SL -5 pts × 1"
    );
    assert_eq!(
        leg_tag_text(&paint, stop, true, false, pnl),
        "#3 SL -5 pts × 1 · on fill"
    );
}

/// The main bracket's tag and the ticket word a leg in one figure: with
/// money chosen, the tag reads the HUD's compact money, never points.
#[test]
fn a_leg_tag_reads_the_figure_the_ticket_leads_with() {
    let paint = LegPaint {
        owner: BracketTarget::Position,
        owner_ref: None,
        leg: Leg::StopLoss,
        side: Side::Buy,
        reference: Decimal::from(100),
        quantity: Decimal::from(2),
        level: Some(Decimal::from(90)),
        other_level: None,
        pending: false,
    };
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
    let reader = PnlReader {
        book: PnlBook::declared_only(&declared),
        settings: &settings,
    };
    let stop = Decimal::from(90);
    let at = signed_points(paint.side, paint.reference, stop, paint.quantity);
    let compact = reader.compact("WINV26", at, paint.quantity);
    assert_eq!(compact, "-4.00 BRL", "ten points on two contracts at 0.20");
    assert_eq!(
        leg_tag_text(&paint, stop, false, false, reader.of("WINV26")),
        format!("SL {compact}")
    );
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

/// The cancel the chart's cross asks for reaches the venue: the order it
/// names is gone from the working list, and its neighbour is untouched.
#[test]
fn a_chart_cancel_removes_exactly_the_order_it_names() {
    let dir = ScratchDir::new("desk-cancel-carry");
    let mut account = marked_account(&dir);
    let mut desk = Desk::default();
    let (first, second) = rest_two_limits(&mut desk, &mut account);

    assert_eq!(
        desk.carry_out(&mut account, ChartCommand::CancelOrder(first)),
        Ok(())
    );

    let left: Vec<_> = account.working_orders().iter().collect();
    assert_eq!(left.len(), 1, "one order is left");
    assert_eq!(left[0].id, second, "the other order is the one that stays");
    assert_eq!(
        left[0].price,
        Some(Decimal::from(90)),
        "and it still rests where it was placed"
    );

    // A stale id, such as a second click on a cross already acted on,
    // changes nothing.
    assert_eq!(
        desk.carry_out(&mut account, ChartCommand::CancelOrder(first)),
        Ok(())
    );
    assert_eq!(account.working_orders().len(), 1, "a stale cancel is inert");
}

/// The drop of an order line's drag reaches the venue: the order keeps its
/// id and moves to the dropped price, and no other order is touched.
#[test]
fn a_chart_reprice_moves_the_order_it_names_and_no_other() {
    let dir = ScratchDir::new("desk-amend-carry");
    let mut account = marked_account(&dir);
    let mut desk = Desk::default();
    let (first, second) = rest_two_limits(&mut desk, &mut account);
    let before: Vec<_> = account.working_orders().to_vec();

    assert_eq!(
        desk.carry_out(
            &mut account,
            ChartCommand::AmendOrder {
                id: first,
                price: Decimal::from(97),
            },
        ),
        Ok(())
    );

    let after = account.working_orders();
    assert_eq!(after.len(), 2, "a reprice neither adds nor removes");
    let moved = after.iter().find(|o| o.id == first).expect("same id");
    assert_eq!(moved.price, Some(Decimal::from(97)), "the line moved");
    assert_eq!(moved.quantity, before[0].quantity, "nothing else changed");
    let other = after.iter().find(|o| o.id == second).expect("neighbour");
    assert_eq!(
        *other, before[1],
        "the other order is byte for byte as it was"
    );
}

/// On the pane's chrome (the tape chip, the lane divider, a floating
/// control) no paper press starts and no paper cursor shows: the aim, its
/// press, a line grab, an armed click and a ✕ all stand down. A drag
/// already in the hand keeps following across it.
#[test]
fn the_panes_chrome_stands_every_paper_press_down() {
    let dir = ScratchDir::new("desk-on-chrome");
    let mut account = marked_account(&dir);
    let mut desk = Desk::default();
    let (first, _) = rest_two_limits(&mut desk, &mut account);
    let on_chrome = |pointer, aiming, pressed| ChartFrame {
        on_chrome: true,
        ..beside_tape(pointer, aiming, pressed)
    };
    let axis = Some(&LinearAxis as &dyn PriceAxis);

    let below = Point::new(700.0, LinearAxis.y(85.0));
    desk.handle_input(&account, &on_chrome(below, true, false), axis);
    assert_eq!(desk.gesture.cmd_preview, None, "no aim on the chrome");
    let aimed = desk.handle_input(&account, &on_chrome(below, true, true), axis);
    assert_eq!(aimed.command, None, "the held key's press rests nothing");

    let on_line = Point::new(700.0, LinearAxis.y(95.0));
    desk.handle_input(&account, &on_chrome(on_line, false, false), axis);
    let band = beside_tape(on_line, false, false).tag_band();
    assert_eq!(
        desk.gesture
            .hover_cursor(&account, on_line, band, &LinearAxis),
        None,
        "the chrome's cursor stands over the line"
    );
    let grabbed = desk.handle_input(&account, &on_chrome(on_line, false, true), axis);
    assert!(!grabbed.owned, "the press on the chrome grabs no line");
    assert_eq!(desk.gesture.drag, PaperDrag::None);

    desk.armed = Some(ArmedPlacement {
        side: Side::Sell,
        kind: EntryKind::Limit,
    });
    let armed = desk.handle_input(
        &account,
        &on_chrome(Point::new(700.0, 50.0), false, true),
        axis,
    );
    assert_eq!(armed.command, None, "the armed click is the chrome's");
    assert!(desk.armed.is_some(), "and the ticket stays armed");
    desk.armed = None;

    let cross = close_button_rect(600.0, clamp_tag_center(on_line.y, 0.0, 400.0)).center();
    let closed = desk.handle_input(&account, &on_chrome(cross, false, true), axis);
    assert_eq!(
        closed.command, None,
        "the ✕ under the chrome cancels nothing"
    );

    desk.handle_input(&account, &beside_tape(on_line, false, true), axis);
    assert_eq!(desk.gesture.drag, PaperDrag::Order(first), "grabbed off it");
    let held = ChartFrame {
        primary_down: true,
        ..on_chrome(Point::new(700.0, LinearAxis.y(92.0)), false, false)
    };
    assert!(desk.handle_input(&account, &held, axis).owned);
    assert!(
        desk.gesture
            .drag_price
            .is_some_and(|price| (price - 92.0).abs() < 1e-6),
        "the drag follows across the chrome"
    );

    let released = ChartFrame {
        primary_released: true,
        ..beside_tape(on_line, false, false)
    };
    desk.handle_input(&account, &released, axis);
    let off = desk.handle_input(&account, &beside_tape(cross, false, true), axis);
    assert_eq!(
        off.command,
        Some(ChartCommand::CancelOrder(first)),
        "off the chrome the same ✕ cancels"
    );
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

/// The aim's chips say what each leg is worth if the order fills and the
/// leg is hit, money and points both, and never the price the gutter chip
/// already shows - the trader's own B3 numbers from the request.
#[test]
fn the_aim_says_what_each_leg_is_worth_and_never_its_price() {
    let (declared, settings) = win_reader_parts();
    let reader = PnlReader {
        book: PnlBook::declared_only(&declared),
        settings: &settings,
    };
    let pnl = reader.of("WINV26");
    let aim = |leg, level: i64, quantity: Option<i64>| AimLeg {
        leg,
        side: Side::Buy,
        entry: Decimal::from(209_755),
        level: Decimal::from(level),
        quantity: quantity.map(Decimal::from),
    };
    assert_eq!(
        aim_leg_text(&aim(Leg::TakeProfit, 210_215, Some(1)), None, true, pnl),
        "TP +92.00 BRL · +460 pts × 1 · 1:1"
    );
    assert_eq!(
        aim_leg_text(&aim(Leg::StopLoss, 209_295, Some(1)), None, true, pnl),
        "SL -92.00 BRL · -460 pts × 1 · 1:1"
    );
    assert_eq!(
        aim_leg_text(
            &aim(Leg::TakeProfit, 210_215, Some(2)),
            Some("2"),
            false,
            pnl
        ),
        "TP +184.00 BRL · +460 pts × 2 · 2",
        "a rung is worth its own slice, and names it"
    );
    assert_eq!(
        aim_leg_text(&aim(Leg::TakeProfit, 210_215, None), None, true, pnl),
        "TP · 1:1",
        "no size to read, no worth to invent"
    );
}

/// A frame where the primary button is held at `pointer`, or let go there.
pub(super) fn held(pointer: Point, down: bool, released: bool) -> ChartFrame {
    ChartFrame {
        primary_down: down,
        primary_released: released,
        ..frame(pointer, false, false)
    }
}

/// A click that never travels, on the position's line or on a leg, flips
/// money and points; a pull from the same line still makes a leg, and the
/// entry line offers the hand, not a refusal.
#[test]
fn a_click_on_the_position_or_a_leg_flips_money_and_points() {
    let dir = ScratchDir::new("desk-flip");
    let mut account = marked_account(&dir);
    let mut desk = Desk::default();
    account.place_intent(quantick_trading::OrderIntent::market(
        Side::Buy,
        Decimal::ONE,
    ));
    account.on_trade(&print(1, 100));
    let entry = Point::new(400.0, 200.0);
    assert_eq!(
        desk.gesture
            .hover_cursor(&account, entry, chart(), &LinearAxis),
        Some(CursorHint::PointingHand)
    );

    let before = account.pnl_primary();
    desk.handle_input(&account, &frame(entry, false, true), Some(&LinearAxis));
    let click = desk.handle_input(&account, &held(entry, false, true), Some(&LinearAxis));
    assert_eq!(click.command, Some(ChartCommand::FlipPnl));
    desk.carry_out(&mut account, ChartCommand::FlipPnl)
        .expect("a flip has nothing to refuse");
    assert_ne!(account.pnl_primary(), before, "the leading figure flipped");
    assert!(desk.take_pnl_flip(), "the host is told to save it");
    assert!(!desk.take_pnl_flip(), "once");

    // The same press, pulled: a take profit is born, nothing flips.
    let target = Point::new(400.0, 150.0);
    desk.handle_input(&account, &frame(entry, false, true), Some(&LinearAxis));
    desk.handle_input(&account, &held(target, true, false), Some(&LinearAxis));
    let pulled = desk.handle_input(&account, &held(target, false, true), Some(&LinearAxis));
    let Some(
        command @ ChartCommand::AmendLeg {
            leg: Leg::TakeProfit,
            ..
        },
    ) = pulled.command
    else {
        panic!("a pull makes a leg, not a flip: {:?}", pulled.command);
    };
    desk.carry_out(&mut account, command).expect("a leg takes");

    // A click on the leg it made flips back.
    desk.handle_input(&account, &frame(target, false, true), Some(&LinearAxis));
    let click = desk.handle_input(&account, &held(target, false, true), Some(&LinearAxis));
    assert_eq!(click.command, Some(ChartCommand::FlipPnl));
    desk.carry_out(&mut account, ChartCommand::FlipPnl)
        .expect("a flip has nothing to refuse");
    assert_eq!(account.pnl_primary(), before, "and back");
}

/// The wheel's distance is for one trade: the order it was rolled for
/// carries it, and the next order - or the aim let go - starts bare.
#[test]
fn the_wheel_distance_is_spent_by_one_trade() {
    let dir = ScratchDir::new("desk-ruler-spent");
    let mut account = marked_account(&dir);
    let mut desk = Desk::default();
    let at = Point::new(400.0, 250.0);
    let mut rolled = frame(at, true, false);
    rolled.scroll_y = 40.0;

    desk.handle_input(&account, &rolled, Some(&LinearAxis));
    assert_eq!(desk.ruler.notches, 1);
    desk.handle_input(&account, &frame(at, false, false), Some(&LinearAxis));
    assert_eq!(desk.ruler.notches, 0, "letting go of the aim puts it away");

    desk.handle_input(&account, &rolled, Some(&LinearAxis));
    let pressed = desk.handle_input(&account, &frame(at, true, true), Some(&LinearAxis));
    let command = pressed.command.expect("the aimed click places");
    desk.carry_out(&mut account, command)
        .expect("the default ticket has no offsets to refuse");
    let order = account.working_orders()[0].clone();
    assert!(
        order
            .bracket
            .parts()
            .next()
            .is_some_and(|part| part.stop_loss.is_some()),
        "the order it was rolled for carries the pair"
    );
    assert_eq!(desk.ruler.notches, 0, "and spends it");
    assert_eq!(
        desk.account_env(&account, Side::Buy, Decimal::from(100))
            .ruler_levels,
        None,
        "a market press after it rests bare"
    );
}

/// A line in the hand follows the pointer and says the snapped price; a line
/// at rest, or one beside the dragged one, keeps its own level.
#[test]
fn a_dragged_line_follows_the_pointer_and_says_the_snapped_price() {
    let dir = ScratchDir::new("desk-shown-level");
    let mut account = marked_account(&dir);
    let mut desk = Desk::default();
    let (first, second) = rest_two_limits(&mut desk, &mut account);
    let rung = |order| PaperDrag::Rung {
        order,
        index: 0,
        leg: Leg::TakeProfit,
    };
    let level = Decimal::from(95);
    for (row, held, line) in [
        ("order", PaperDrag::Order(first), PaperDrag::Order(first)),
        ("rung", rung(first), rung(first)),
    ] {
        let gesture = Gesture {
            drag: held,
            drag_price: Some(97.4),
            ..Gesture::default()
        };
        let shown = gesture
            .shown_level(line, Some(level), &account)
            .expect("a held line shows");
        assert!(shown.held, "{row}: the hand holds it");
        assert!(
            (shown.price - 97.4).abs() < 1e-9,
            "{row}: it follows the pointer"
        );
        assert_eq!(
            shown.level,
            Decimal::from(97),
            "{row}: it says the snapped price"
        );

        let beside = match line {
            PaperDrag::Order(_) => PaperDrag::Order(second),
            _ => rung(second),
        };
        let resting = gesture
            .shown_level(beside, Some(level), &account)
            .expect("a resting line shows");
        assert!(!resting.held, "{row}: the line beside it is not held");
        assert_eq!(resting.level, level, "{row}: and keeps its own level");
        assert!(
            (resting.price - 95.0).abs() < 1e-9,
            "{row}: at its own price"
        );
    }
    let idle = Gesture::default();
    assert!(
        !idle
            .shown_level(PaperDrag::None, Some(level), &account)
            .expect("a level shows")
            .held,
        "no line is held while nothing is dragged"
    );
}

/// A create-drag holds its leg only while that leg does not exist: the
/// preview rides the pointer, and a leg that already rests keeps its level.
#[test]
fn a_creating_leg_shows_only_while_absent() {
    let dir = ScratchDir::new("desk-creating-leg");
    let account = marked_account(&dir);
    let owner = BracketTarget::Position;
    let line = PaperDrag::Leg {
        owner,
        leg: Leg::StopLoss,
    };
    let creating = Gesture {
        drag: PaperDrag::CreateLeg {
            owner,
            leg: Leg::StopLoss,
        },
        drag_price: Some(93.2),
        ..Gesture::default()
    };
    let preview = creating
        .shown_level(line, None, &account)
        .expect("the leg being created shows");
    assert!(preview.held, "the absent leg rides the hand");
    assert_eq!(preview.level, Decimal::from(93));

    let rests = creating
        .shown_level(line, Some(Decimal::from(95)), &account)
        .expect("a resting leg shows");
    assert!(!rests.held, "an existing leg is not the one being created");
    assert_eq!(rests.level, Decimal::from(95));

    let other = PaperDrag::Leg {
        owner,
        leg: Leg::TakeProfit,
    };
    assert_eq!(
        creating.shown_level(other, None, &account),
        None,
        "the other absent leg shows nothing"
    );
    assert_eq!(
        Gesture::default().shown_level(line, None, &account),
        None,
        "and with no hand an absent leg shows nothing"
    );
}

/// The open tag names the plate and the level it shows, and an order that can
/// cancel itself says where, in the tag and in the dock's row alike.
#[test]
fn an_expanded_order_tag_carries_its_plate_and_cancel_level() {
    let dir = ScratchDir::new("desk-order-words");
    let mut account = marked_account(&dir);
    let mut desk = Desk::default();
    let (first, _) = rest_two_limits(&mut desk, &mut account);
    let mut order = account
        .working_orders()
        .iter()
        .find(|order| order.id == first)
        .expect("the first limit rests")
        .clone();
    let plate = account.plate_id(first);
    let shown = Decimal::from(96);

    assert_eq!(order_tag_text(&order, plate, shown, false), "BUY LMT 1");
    assert_eq!(
        order_tag_text(&order, plate, shown, true),
        format!("#{plate} BUY LMT 1 @ 96")
    );
    assert_eq!(order_row_text(&order), "LMT 1 @ 95");

    order.cancel_at = Some(Decimal::from(105));
    assert_eq!(
        order_tag_text(&order, plate, shown, false),
        "BUY LMT 1",
        "the pill stays short"
    );
    assert_eq!(
        order_tag_text(&order, plate, shown, true),
        format!("#{plate} BUY LMT 1 @ 96 · cancels @ 105")
    );
    assert_eq!(order_row_text(&order), "LMT 1 @ 95 · cancels @ 105");
    assert_eq!(
        rung_tag_text(
            Leg::TakeProfit,
            Side::Buy,
            Decimal::from(95),
            Decimal::from(99),
            Decimal::ONE,
            PnlReader::plain().of("DESKX"),
        ),
        "TP 99 · 1 · +4 pts × 1"
    );
}

/// The chart menu offers all four resting entries at the clicked price; the
/// two that cannot rest there are refused in the sim core's own words.
#[test]
fn the_context_menu_entries_rest_only_on_their_side_of_the_market() {
    let mark = Decimal::from(100);
    for (row, price, valid) in [
        (
            "below the market",
            Decimal::from(95),
            [true, false, false, true],
        ),
        (
            "above the market",
            Decimal::from(105),
            [false, true, true, false],
        ),
    ] {
        let entries = context_entries(Some(Decimal::from(2)), price, mark);
        let shape: Vec<_> = entries
            .iter()
            .map(|entry| (entry.side, entry.kind))
            .collect();
        assert_eq!(
            shape,
            [
                (Side::Buy, EntryKind::Limit),
                (Side::Buy, EntryKind::Stop),
                (Side::Sell, EntryKind::Limit),
                (Side::Sell, EntryKind::Stop),
            ],
            "{row}"
        );
        for (entry, valid) in entries.iter().zip(valid) {
            assert_eq!(entry.refusal.is_none(), valid, "{row}: {}", entry.label);
        }
        assert_eq!(entries[0].label, format!("BUY 2 limit @ {price}"), "{row}");
    }
    let below = context_entries(Some(Decimal::ONE), Decimal::from(95), mark);
    assert_eq!(
        below[1].refusal.as_deref(),
        Some(
            "a buy stop must sit above the market (it chases strength) - to buy below the market use a limit"
        ),
        "a refusal speaks the sim core's words"
    );
    assert_eq!(
        below[2].refusal.as_deref(),
        Some(
            "a sell limit at or below the market would fill immediately - use a market order, or a stop to sell a breakdown"
        )
    );
    let no_size = context_entries(None, Decimal::from(95), mark);
    assert_eq!(no_size[3].label, "SELL ? stop @ 95", "no size reads `?`");
}

/// The cmd block speaks only while the gesture is on: where a stated kind may
/// aim, then the keys, or a warning when both sides share one.
#[test]
fn the_cmd_block_says_where_the_aim_shows_and_which_keys_hold_it() {
    let on = CmdTradingSettings::default();
    let lines = |settings: CmdTradingSettings| -> Vec<(String, bool)> {
        settings
            .guidance()
            .into_iter()
            .map(|line| (line.text, line.warn))
            .collect()
    };
    let hold = "hold Shift over the chart to buy, Alt to sell - the dashed line shows where, and the click places it. Roll the wheel while holding to walk a stop and target out from the aim; roll back to zero, or press the wheel, to leave the aim as it was";
    for (row, settings, expected) in [
        (
            "off",
            CmdTradingSettings {
                enabled: false,
                ..on
            },
            vec![],
        ),
        ("auto", on, vec![(hold.to_owned(), false)]),
        (
            "limit",
            CmdTradingSettings {
                kind: CmdEntryKind::Limit,
                ..on
            },
            vec![
                (
                    format!(
                        "the aim shows only where a {} can rest: below it to buy, above it to sell the market",
                        CmdEntryKind::Limit.label()
                    ),
                    false,
                ),
                (hold.to_owned(), false),
            ],
        ),
        (
            "shared key",
            CmdTradingSettings {
                sell: on.buy,
                kind: CmdEntryKind::Stop,
                ..on
            },
            vec![
                (
                    format!(
                        "the aim shows only where a {} can rest: above it to buy, below it to sell the market",
                        CmdEntryKind::Stop.label()
                    ),
                    false,
                ),
                (
                    "buy and sell share a key - the gesture stays hidden until they differ"
                        .to_owned(),
                    true,
                ),
            ],
        ),
    ] {
        assert_eq!(lines(settings), expected, "{row}");
    }
}

/// Breakeven moves the stop to the average entry only while the position is
/// in profit at the last print - at or past the entry it would widen the
/// risk - and Close 50% exits half the open quantity, on either side.
#[test]
fn breakeven_waits_for_profit_and_close_half_takes_half() {
    let desk = Desk::default();
    for (side, profit, loss) in [(Side::Buy, 101, 99), (Side::Sell, 99, 101)] {
        let dir = ScratchDir::new("desk-position-actions");
        let mut account = marked_account(&dir);
        let flat = desk.position_actions(&account);
        assert_eq!((flat.breakeven, flat.close_half), (None, None), "flat");
        account.place_intent(quantick_trading::OrderIntent::market(
            side,
            Decimal::from(3),
        ));
        account.on_trade(&print(1, 100));
        let rows = [
            ("at the entry", 100, None),
            ("past it", loss, None),
            ("in profit", profit, Some(Decimal::from(100))),
        ];
        for (agg_id, (name, mark, breakeven)) in (2..).zip(rows) {
            account.on_trade(&print(agg_id, mark));
            let actions = desk.position_actions(&account);
            assert_eq!(actions.breakeven, breakeven, "{side:?} {name}");
            assert_eq!(
                actions.close_half,
                Some(Decimal::new(15, 1)),
                "{side:?} {name}"
            );
        }
    }
}
