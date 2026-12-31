//! A tab's paper trading, driven without a window: the desk's text and the
//! account's money path joined by [`TabPaper`].
//!
//! The account journals to an empty folder path and is never named a
//! symbol unless a test says so, and a close on an unnamed account writes
//! nothing to disk — so these tests own no files. The journal's bytes are
//! `quantick_paper`'s own tests.

use std::path::PathBuf;

use quantick_chart::flow_geometry::FlowRect;
use quantick_chart::geometry::PriceScale;
use quantick_chart::price_view::PriceView;
use quantick_engine::{Side, Trade};
use quantick_paper::account::ExitChoice;
use quantick_paper::desk::geometry::{TAG_GAP_PX, bracket_handle_rect};
use quantick_paper::desk::{OpenTag, PaperDrag, TagKey};
use quantick_paper::order_strategies::{OrderStrategy, StrategyRow};
use quantick_paper::route::UNREAD_BLOCK;
use quantick_paper::{PaperAccount, fake_broker};
use quantick_strategy::runner::StrategyPort;
use quantick_trading::{
    Command, OrderId, OrderIntent, POSITION_UNKNOWN, RejectReason, TradeMode, VenueEvent,
};
use rust_decimal::Decimal;

use crate::paper::{CaptureHooks, TabPaper, TradeCommand, TradeRefusal, order_tag_band};

fn flat() -> TabPaper {
    TabPaper::new(PaperAccount::with_trades_dir(PathBuf::new()))
}

fn print(agg_id: u64, price: i64) -> Trade {
    Trade {
        agg_id,
        timestamp_ms: i64::try_from(agg_id).expect("small test ids") * 1000,
        price: Decimal::from(price),
        quantity: Decimal::ONE,
        side: Side::Buy,
    }
}

/// A tag ends clear of the band a closed axis is scaled from, whether the candles
/// or the whole plot hold it; an open axis and no scale at all change nothing.
#[test]
fn a_closed_axis_takes_the_order_tags_up_to_its_grab_band() {
    let across = |right: f32| FlowRect {
        left: 0.0,
        top: 0.0,
        right,
        bottom: 400.0,
    };
    let mut view = PriceView::new();
    let open = view.scale((90.0, 110.0), 0.0, 400.0);
    assert!(view.set_axis_open(false));
    let closed = view.scale((90.0, 110.0), 0.0, 400.0);
    // What stays between a tag and the end of its band, which never passes the plot.
    let tags = closed.inside_tags().expect("a closed axis");
    let clear = (800.0 - tags + TAG_GAP_PX).min(800.0);
    let plot = across(800.0);
    for (candles, scale, band) in [
        (800.0, Some(&open), 800.0),
        (800.0, None, 800.0),
        (500.0, Some(&open), 500.0),
        (800.0, Some(&closed), clear),
        (500.0, Some(&closed), 500.0 - tags + TAG_GAP_PX),
        (0.0, Some(&open), 800.0),
        (0.0, Some(&closed), clear),
    ] {
        let found = order_tag_band(across(candles), plot, scale);
        assert_eq!(found, across(band), "candles end at {candles}");
    }
}

/// On a closed axis the pointer's price tag would cover an order label's price and
/// cancel mark, so it stands aside over the line and while the line is held.
#[test]
fn an_order_label_keeps_the_pointers_price_off_a_closed_axis() {
    let mut paper = flat();
    paper.seed(&print(0, 100));
    let limit = quantick_trading::OrderIntent::limit(Side::Buy, Decimal::ONE, Decimal::from(95));
    let events = paper.account.venue_mut().submit(limit);
    paper.account.handle_events(events);
    let mut view = PriceView::new();
    let open = view.scale((90.0, 110.0), 0.0, 400.0);
    assert!(view.set_axis_open(false));
    let closed = view.scale((90.0, 110.0), 0.0, 400.0);
    let tags = FlowRect {
        left: 0.0,
        top: 0.0,
        right: 796.0,
        bottom: 400.0,
    };
    let row = closed.y(95.0);
    let takes = |paper: &TabPaper, at: [f32; 2], scale: &PriceScale| {
        paper.label_takes_pointer_price(at, tags, scale)
    };
    let id = paper.working_orders()[0].id;
    let over = [780.0, row];
    assert!(!takes(&paper, over, &closed), "no label is open");
    paper.desk.gesture.open_tags = vec![OpenTag {
        key: TagKey::Order(id),
        cancel: true,
    }];
    assert!(takes(&paper, over, &closed), "over its open label");
    assert!(!takes(&paper, over, &open), "an open axis has its column");
    paper.desk.gesture.open_tags.clear();
    paper.desk.gesture.drag = PaperDrag::Order(id);
    let away = [780.0, row - 60.0];
    assert!(takes(&paper, away, &closed), "while it is dragged");
    paper.desk.gesture.drag = PaperDrag::None;

    paper.market(Side::Buy);
    paper.on_trade(&print(1, 100));
    let entry = closed.y(100.0);
    assert!(takes(&paper, [780.0, entry], &closed), "a position's label");
    assert!(
        !takes(&paper, [900.0, entry], &closed),
        "none over the tape"
    );
    let handle = bracket_handle_rect(tags.right, entry, false).center();
    let handle = [handle.x, handle.y];
    assert!(takes(&paper, handle, &closed), "over a handle's word");
}

/// C4: a reversal is one market order for twice the size — the long closes
/// as a journaled trade and a short of the same quantity opens, protected
/// by the ticket's offsets.
#[test]
fn reverse_flips_a_filled_market_position() {
    let mut paper = flat();
    paper.desk.ticket.qty_text = "2".to_owned();
    paper.seed(&print(0, 100));
    paper.market(Side::Buy);
    paper.on_trade(&print(1, 100));
    let long = paper.account.venue().position().expect("the buy filled");
    assert_eq!((long.side, long.quantity), (Side::Buy, Decimal::from(2)));
    assert!(paper.session_trades().is_empty(), "nothing closed yet");
    let _ = paper.account.take_journal_changed();

    paper.desk.ticket.stop_offset_text = "5".to_owned();
    paper.reverse_position();
    paper.on_trade(&print(2, 100));

    let short = paper
        .account
        .venue()
        .position()
        .expect("reversed, not flat");
    assert_eq!(short.side, Side::Sell);
    assert_eq!(short.quantity, Decimal::from(2), "the same quantity");
    assert_eq!(
        short.stop_loss,
        Some(Decimal::from(105)),
        "the new short is protected by the ticket's offset"
    );
    assert_eq!(paper.session_trades().len(), 1, "the long closed once");
    assert!(
        paper.account.take_journal_changed(),
        "and the close went through the journal"
    );
}

/// The position card's presses reach the venue as commands: Breakeven
/// moves the stop and keeps the target, Close 50% exits half and leaves
/// the rest with its entry and brackets.
#[test]
fn a_bracket_edit_and_a_partial_close_change_the_open_position() {
    let mut paper = flat();
    paper.desk.ticket.qty_text = "2".to_owned();
    paper.seed(&print(0, 100));
    paper.market(Side::Buy);
    paper.on_trade(&print(1, 100));
    paper.on_trade(&print(2, 105));

    let breakeven = paper.execute(TradeCommand::SetBracket {
        stop_loss: Some(Decimal::from(100)),
        take_profit: Some(Decimal::from(120)),
    });
    assert_eq!(breakeven.refusal, None);
    assert!(!breakeven.events.is_empty(), "the venue answered");
    let long = paper.account.venue().position().expect("still long");
    assert_eq!(
        (long.stop_loss, long.take_profit),
        (Some(Decimal::from(100)), Some(Decimal::from(120)))
    );

    let half = paper.execute(TradeCommand::ClosePartial {
        quantity: Decimal::ONE,
    });
    assert_eq!(half.refusal, None);
    paper.on_trade(&print(3, 106));
    let rest = paper.account.venue().position().expect("half stays open");
    assert_eq!(
        (rest.quantity, rest.avg_price, rest.stop_loss),
        (Decimal::ONE, Decimal::from(100), Some(Decimal::from(100)))
    );
    assert_eq!(paper.session_trades().len(), 1, "the half closed once");
}

/// C5: a live print reaches a resting limit through the tab, and its
/// bracket's target closes it as a journaled trade - the flag the host
/// reads to re-read an open report.
#[test]
fn a_live_print_fills_a_resting_limit_and_its_target_journals_the_close() {
    let mut paper = flat();
    paper.seed(&print(0, 100));
    let events = paper.account.venue_mut().submit(
        quantick_trading::OrderIntent::limit(Side::Buy, Decimal::ONE, Decimal::from(95))
            .with_bracket(quantick_trading::Bracket::whole(
                None,
                Some(Decimal::from(105)),
            )),
    );
    paper.account.handle_events(events);
    assert_eq!(paper.working_orders().len(), 1, "the limit rests");

    paper.on_trade(&print(1, 95));
    assert!(
        !paper.is_flat(),
        "the print crossed the limit and it filled"
    );
    let _ = paper.account.take_journal_changed();

    paper.on_trade(&print(2, 105));
    assert!(paper.is_flat(), "the target closed it");
    assert_eq!(paper.session_trades().len(), 1);
    assert!(paper.account.take_journal_changed(), "through the journal");
}

#[test]
fn reversing_a_flat_account_places_nothing() {
    let mut paper = flat();
    paper.seed(&print(0, 100));
    paper.reverse_position();
    assert!(paper.is_flat());
    assert!(paper.working_orders().is_empty());
    assert!(paper.account.peek_toast().is_none(), "nothing to say");
}

#[test]
fn a_bad_offset_toasts_and_blocks_the_order() {
    let mut paper = flat();
    paper.seed(&print(0, 100));
    paper.desk.ticket.stop_offset_text = "abc".to_owned();
    paper.market(Side::Buy);
    paper.on_trade(&print(1, 100));
    assert!(paper.is_flat(), "no order reached the venue");
    assert!(
        paper.account.peek_toast().is_some(),
        "the refusal teaches, never silent"
    );
}

#[test]
fn an_accepted_market_entry_puts_the_ruler_away() {
    let mut paper = flat();
    paper.seed(&print(0, 100));
    assert_eq!(paper.set_ruler_ticks(3), 3);
    paper.market(Side::Buy);
    assert_eq!(paper.ruler_ticks(), 0, "the distance was for this trade");
}

/// The opening instrument is arrival, not departure: a ruler standing
/// before the first symbol survives it, and only leaving one forgets.
#[test]
fn the_first_symbol_of_a_session_keeps_a_standing_ruler() {
    let mut paper = flat();
    paper.desk.ruler.notches = 6;
    assert!(paper.set_symbol("BTCUSDT"));
    assert_eq!(paper.ruler_ticks(), 6, "arriving is not a switch");
    assert!(
        !paper.set_symbol("BTCUSDT"),
        "the same symbol changes nothing"
    );
    assert!(paper.set_symbol("WIN$N"));
    assert_eq!(paper.ruler_ticks(), 0, "leaving one still forgets");
}

/// Leaving the symbol, or a drawing tool taking the hand, ends a press on an
/// entry: its release then sends nothing.
#[test]
fn a_new_symbol_and_another_owner_of_the_hand_end_the_press() {
    use quantick_paper::desk::gesture::{EntryPress, PressedEntry};
    let ends: [fn(&mut TabPaper); 2] = [TabPaper::stand_down, |paper| {
        assert!(paper.set_symbol("WIN$N"));
    }];
    for end in ends {
        let mut paper = flat();
        assert!(paper.set_symbol("BTCUSDT"));
        paper.desk.gesture.entry_press = Some(EntryPress {
            pane: 0,
            pass: 0,
            at: quantick_paper::desk::Point::default(),
            entry: PressedEntry {
                armed: None,
                side: Side::Buy,
                kind: None,
                raw_price: 100.0,
                price: Decimal::from(100),
                quantity: None,
                bracket: None,
            },
            refusal: None,
        });
        end(&mut paper);
        assert_eq!(paper.desk.gesture.entry_press, None);
    }
}

#[test]
fn a_timeline_reset_flattens_and_empties_the_hand() {
    let mut paper = flat();
    paper.seed(&print(0, 100));
    paper.market(Side::Buy);
    paper.on_trade(&print(1, 100));
    let _ = paper.account.take_toast();
    paper.desk.armed = Some(quantick_paper::desk::ArmedPlacement {
        side: Side::Buy,
        kind: quantick_trading::EntryKind::Limit,
    });

    paper.on_timeline_reset();

    assert!(paper.is_flat());
    assert!(paper.desk.armed.is_none(), "an armed click dies with it");
    assert_eq!(paper.session_trades().len(), 1, "the flatten is a trade");
}

#[test]
fn a_timeline_reset_that_sweeps_orders_says_so() {
    let mut paper = flat();
    paper.seed(&print(0, 100));
    let events = paper
        .account
        .venue_mut()
        .submit(quantick_trading::OrderIntent::limit(
            Side::Buy,
            Decimal::ONE,
            Decimal::from(90),
        ));
    paper.account.handle_events(events);
    assert_eq!(paper.working_orders().len(), 1);
    let _ = paper.account.take_toast();

    paper.on_timeline_reset();

    assert!(paper.working_orders().is_empty());
    assert_eq!(
        paper.account.peek_toast().map(String::as_str),
        Some(super::paper::RESET_ORDERS_TOAST),
        "a sweep is never silent"
    );
}

#[test]
fn a_quiet_timeline_reset_says_nothing() {
    let mut paper = flat();
    paper.on_timeline_reset();
    assert!(paper.account.peek_toast().is_none());
}

/// A saved flatten is never silent and outranks the sweep; an unsaved one
/// leaves the could-not-save warning standing.
#[test]
fn a_saved_flatten_says_so_and_an_unsaved_one_leaves_the_warning() {
    use super::paper::{RESET_POSITION_TOAST, reset_toast};
    use quantick_paper::account::TimelineReset;
    let reset = |had_position, all_saved| TimelineReset {
        had_position,
        had_orders: true,
        all_saved,
    };
    assert_eq!(reset_toast(reset(true, true)), Some(RESET_POSITION_TOAST));
    assert_eq!(reset_toast(reset(true, false)), None);
    assert_eq!(reset_toast(reset(false, false)), None);
}

/// The steppers walk the instrument's own size step: a hard-coded 1 moved
/// a crypto size by a hundred thousand steps.
#[test]
fn the_quantity_steppers_walk_the_instruments_own_size_step() {
    let mut paper = flat();
    paper.set_symbol("BTCUSDT");
    let money = quantick_trading::InstrumentMoney {
        point_value: Decimal::ONE,
        size_step: Decimal::new(1, 5),
        min_size: Decimal::new(1, 5),
        max_size: None,
        currency: quantick_trading::Currency::new("USDT").expect("USDT"),
        source: quantick_trading::MoneySource::Declared,
    };
    let book = [("BTCUSDT".to_owned(), money)].into_iter().collect();
    paper.account.set_instrument_money(book);
    paper.desk.ticket.qty_text = "0.00002".to_owned();
    paper.step_quantity(Decimal::ONE);
    assert_eq!(paper.desk.ticket.qty_text, "0.00003");
    paper.step_quantity(-Decimal::ONE);
    assert_eq!(paper.desk.ticket.qty_text, "0.00002");
}

#[test]
fn the_strategy_port_reaches_the_account() {
    let mut paper = flat();
    paper.seed(&print(0, 100));
    assert!(StrategyPort::is_flat(&paper));
    let events = paper.apply(Command::PlaceMarket {
        side: Side::Buy,
        quantity: Decimal::ONE,
        bracket: quantick_trading::Bracket::none(),
    });
    assert!(
        matches!(events.as_slice(), [VenueEvent::Placed(_)]),
        "the command reached the venue: {events:?}"
    );
    paper.on_trade(&print(1, 100));
    assert!(!StrategyPort::is_flat(&paper), "and it filled");
}

#[test]
fn a_script_borrows_the_typed_ticket_size_only_while_fixed_risk_is_off() {
    let mut paper = flat();
    paper.desk.ticket.qty_text = "3".to_owned();
    assert_eq!(
        StrategyPort::ticket_quantity(&paper),
        Some(Decimal::from(3))
    );
    paper
        .account
        .set_risk_settings(quantick_paper::risk_sizing::RiskSettings {
            basis: quantick_paper::risk_sizing::RiskBasis::Amount,
            amount: Decimal::from(100),
            ..Default::default()
        });
    assert_eq!(
        StrategyPort::ticket_quantity(&paper),
        None,
        "fixed risk sizes by the ticket's stop, which the script does not carry"
    );
}

/// A capture's orders rest on the first print with a mark, once. Where they
/// rest is `quantick_paper::account::capture_orders`'s, tested there.
#[test]
fn staged_capture_orders_rest_on_the_first_print_once() {
    let mut paper = flat();
    paper.stage_capture(CaptureHooks {
        orders: Some("1"),
        ..CaptureHooks::default()
    });
    paper.on_trade(&print(1, 100_000));
    assert_eq!(paper.working_orders().len(), 2, "one rung, both sides");
    paper.on_trade(&print(2, 100_000));
    assert_eq!(paper.working_orders().len(), 2, "a second print adds none");
}

/// One rule for every command but an entry: while the broker has not said what
/// is open, each is refused aloud, where a press on nothing would be silent.
#[test]
fn no_command_is_silent_before_the_broker_is_read() {
    let commands = [
        TradeCommand::Cancel { id: OrderId(1) },
        TradeCommand::CancelAll,
        TradeCommand::protect_leg(true, None),
        TradeCommand::ClosePartial {
            quantity: Decimal::ONE,
        },
        TradeCommand::Close,
        TradeCommand::Reverse,
        TradeCommand::Flatten,
    ];
    let (venue, script) = fake_broker::broker(TradeMode::Real);
    script.borrow_mut().unread = true;
    let mut paper = flat();
    paper.account.attach_broker(venue);
    let refused = VenueEvent::Rejected(RejectReason::Blocked(UNREAD_BLOCK));
    for command in commands {
        let outcome = paper.execute(command.clone());
        assert_eq!(
            outcome.events,
            std::slice::from_ref(&refused),
            "{command:?}"
        );
        assert!(paper.take_toast().is_some(), "{command:?}");
    }
}

/// A listed position that does not read is not "flat": what needs its side or
/// size is refused in those words, and a flatten goes out.
#[test]
fn a_position_that_does_not_read_is_refused_by_name_and_flattened() {
    let (venue, script) = fake_broker::broker(TradeMode::Real);
    script.borrow_mut().position_unknown = true;
    let mut paper = flat();
    paper.account.attach_broker(venue);
    for command in [
        TradeCommand::protect_leg(true, None),
        TradeCommand::ClosePartial {
            quantity: Decimal::ONE,
        },
        TradeCommand::Close,
        TradeCommand::Reverse,
    ] {
        let _ = paper.execute(command.clone());
        let toast = paper.take_toast().unwrap_or_default();
        assert!(toast.contains(POSITION_UNKNOWN), "{command:?}: {toast}");
    }
    let _ = paper.execute(TradeCommand::Flatten);
    assert_eq!(script.borrow().flattens, 1);
}

/// A call naming no levels takes the plan; resting, it outlives a position,
/// so one that would only reduce is refused too.
#[test]
fn a_resting_call_without_levels_is_refused_under_an_unusable_plan() {
    let mut paper = flat();
    paper.seed(&print(0, 100));
    paper.market(Side::Buy);
    paper.on_trade(&print(1, 100));
    paper.account.add_order_strategy(OrderStrategy {
        name: "Partial".to_owned(),
        rows: vec![StrategyRow {
            share_percent: Decimal::from(80),
            gain_ticks: Some(2),
            loss_ticks: Some(2),
            gain_points: None,
            loss_points: None,
        }],
    });
    paper.account.choose_exit(ExitChoice::Plan(0));
    let intent = OrderIntent::limit(Side::Sell, Decimal::ONE, Decimal::from(110));
    let outcome = paper.execute(TradeCommand::Place {
        intent: Box::new(intent),
    });
    assert!(
        matches!(&outcome.refusal, Some(TradeRefusal::Ticket(said)) if said.contains("close 80%")),
        "{:?}",
        outcome.refusal
    );
    assert!(paper.working_orders().is_empty());
}
