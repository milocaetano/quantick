//! The named trade calls, decided where the tab decides them: what each
//! input states, and what the desk answers. The control plane only decodes
//! and journals (`quantick_control_handlers::trade`).
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
#![allow(clippy::unreachable)]

use crate::error::SessionError;
use std::path::PathBuf;

use quantick_engine::{Side, Trade};
use quantick_paper::PaperAccount;
use quantick_trading::{Bracket, OrderId, OrderIntent};
use rust_decimal::Decimal;
use serde_json::{Value, json};

use super::*;
use crate::paper::{NOTHING_TO_REVERSE, TabPaper, TradeRefusal};

fn print(agg_id: u64, price: i64) -> Trade {
    Trade {
        agg_id,
        timestamp_ms: i64::try_from(agg_id).expect("small test ids") * 1000,
        price: Decimal::from(price),
        quantity: Decimal::ONE,
        side: Side::Buy,
    }
}

/// A desk marked at 100 that journals nowhere.
fn marked() -> TabPaper {
    let mut paper = TabPaper::new(PaperAccount::with_trades_dir(PathBuf::new()));
    paper.seed(&print(0, 100));
    paper
}

fn command<C>(input: Value) -> Result<TradeCommand, SessionError>
where
    C: serde::de::DeserializeOwned,
    TradeCommand: TryFrom<C, Error = SessionError>,
{
    TradeCommand::try_from(serde_json::from_value::<C>(input).expect("the input decodes"))
}

/// Run one call on `paper` and answer as the wire does.
fn call<C>(paper: &mut TabPaper, input: Value) -> TradeResult
where
    C: serde::de::DeserializeOwned,
    TradeCommand: TryFrom<C, Error = SessionError>,
{
    let outcome = paper.execute(command::<C>(input).expect("states an order"));
    assert_eq!(outcome.refusal, None, "the tab refused it");
    TradeResult::of(&paper.account, paper.ruler_ticks(), &outcome.events)
}

/// C1: a named call states the very command a click sends, so the two run
/// one decision in `TabPaper::execute`.
#[test]
fn each_call_states_the_command_a_click_sends() {
    let limit = OrderIntent::limit(Side::Buy, Decimal::from(2), Decimal::from(99))
        .with_bracket(Bracket::whole(Some(Decimal::from(95)), None));
    assert_eq!(
        command::<PlaceInput>(
            json!({ "side": "buy", "kind": "limit", "quantity": "2", "price": " 99 ", "stop_loss": "95" })
        ),
        Ok(TradeCommand::Place {
            intent: Box::new(limit)
        })
    );
    assert_eq!(
        command::<PlaceInput>(json!({ "side": "sell", "kind": "market", "quantity": "1" })),
        Ok(TradeCommand::Place {
            intent: Box::new(OrderIntent::market(Side::Sell, Decimal::ONE))
        })
    );
    assert_eq!(
        command::<PlaceInput>(json!({ "side": "buy", "kind": "market" })),
        Ok(TradeCommand::Market { side: Side::Buy }),
        "no quantity is BUY's: the ticket sizes it"
    );
    assert_eq!(
        command::<BracketInput>(json!({ "order_id": 3, "take_profit": "110" })),
        Ok(TradeCommand::Amend {
            id: OrderId(3),
            bracket: Box::new(Bracket::whole(None, Some(Decimal::from(110)))),
        })
    );
    assert_eq!(
        command::<CancelInput>(json!({ "order_id": 3 })),
        Ok(TradeCommand::Cancel { id: OrderId(3) })
    );
    assert_eq!(
        command::<FlattenInput>(json!({})),
        Ok(TradeCommand::Flatten)
    );
    assert_eq!(
        command::<ReverseInput>(json!({})),
        Ok(TradeCommand::Reverse)
    );
}

/// An input that states no order says why, naming the field.
#[test]
fn an_input_that_states_no_order_is_refused_with_the_reason() {
    let market_with_price =
        json!({ "side": "buy", "kind": "market", "quantity": "1", "price": "99" });
    assert!(
        command::<PlaceInput>(market_with_price)
            .is_err_and(|reason| reason.to_string().contains("a market order has no price"))
    );
    let resting_without_price = json!({ "side": "buy", "kind": "stop", "quantity": "1" });
    assert_eq!(
        command::<PlaceInput>(resting_without_price),
        Err(SessionError::input(
            "a limit or stop needs the price it rests at"
        ))
    );
    for unsized_order in [
        json!({ "side": "buy", "kind": "limit", "price": "99" }),
        json!({ "side": "buy", "kind": "market", "stop_loss": "95" }),
        json!({ "side": "sell", "kind": "market", "take_profit": "90" }),
    ] {
        assert_eq!(
            command::<PlaceInput>(unsized_order.clone()),
            Err(SessionError::input(TICKET_SIZES_A_BARE_MARKET)),
            "{unsized_order}"
        );
    }
    let bad_quantity = json!({ "side": "buy", "kind": "market", "quantity": "two" });
    assert!(
        command::<PlaceInput>(bad_quantity)
            .is_err_and(|reason| reason.to_string().starts_with("quantity: "))
    );
    let bad_leg = json!({ "order_id": 1, "stop_loss": "x" });
    assert!(
        command::<BracketInput>(bad_leg)
            .is_err_and(|reason| reason.to_string().starts_with("stop_loss: "))
    );
    assert!(
        serde_json::from_value::<FlattenInput>(json!({ "size": "1" })).is_err(),
        "a position call takes nothing"
    );
}

/// The two position inputs are one wire shape under the published name.
#[test]
fn both_position_calls_publish_one_input_shape() {
    let flatten = serde_json::to_value(schemars::schema_for!(FlattenInput)).unwrap();
    let reverse = serde_json::to_value(schemars::schema_for!(ReverseInput)).unwrap();
    assert_eq!(flatten, reverse);
    assert_eq!(flatten["title"], "PositionInput");
}

/// An order is placed, bracketed, refused and cancelled by name, and every
/// answer reads the desk back; a refusal is the venue's own words and
/// changes nothing.
#[test]
fn the_answer_reads_the_desk_back_after_every_call() {
    let mut paper = marked();
    let placed = call::<PlaceInput>(
        &mut paper,
        json!({ "side": "buy", "kind": "limit", "quantity": "2", "price": "99" }),
    );
    assert!(placed.accepted && placed.simulated);
    assert_eq!(placed.mark_price.as_deref(), Some("100"));
    assert_eq!(placed.working_orders[0].kind, "limit");
    assert_eq!(placed.working_orders[0].side, "buy");
    assert_eq!(placed.working_orders[0].quantity, "2");
    let id = placed.order_id.expect("the venue named it");

    let bracketed = call::<BracketInput>(
        &mut paper,
        json!({ "order_id": id, "stop_loss": "98", "take_profit": "101" }),
    );
    assert!(bracketed.accepted);
    assert_eq!(bracketed.working_orders[0].stop_loss.as_deref(), Some("98"));
    assert_eq!(
        bracketed.working_orders[0].take_profit.as_deref(),
        Some("101")
    );

    let refused = call::<BracketInput>(&mut paper, json!({ "order_id": id, "stop_loss": "100" }));
    assert!(!refused.accepted);
    assert!(
        refused
            .rejected_because
            .as_deref()
            .is_some_and(|reason| reason.contains("stop loss")),
        "{refused:?}"
    );
    assert_eq!(
        refused.working_orders[0].stop_loss.as_deref(),
        Some("98"),
        "a refusal changed nothing"
    );

    let through = call::<PlaceInput>(
        &mut paper,
        json!({ "side": "buy", "kind": "limit", "quantity": "1", "price": "101" }),
    );
    assert!(
        through
            .rejected_because
            .as_deref()
            .is_some_and(|reason| reason.contains("fill immediately")),
        "{through:?}"
    );

    let cancelled = call::<CancelInput>(&mut paper, json!({ "order_id": id }));
    assert!(cancelled.accepted);
    assert_eq!(cancelled.order_id, Some(id));
    assert!(cancelled.working_orders.is_empty());
}

/// An order that went because it only reduced says what it would open once
/// less than its size is held.
#[test]
fn a_reduction_larger_than_the_position_left_says_what_it_would_open() {
    let mut paper = marked();
    let order = |side, kind, quantity, price| json!({ "side": side, "kind": kind, "quantity": quantity, "price": price });
    call::<PlaceInput>(&mut paper, order("buy", "market", "2", None::<&str>));
    paper.on_trade(&print(2, 100));
    let placed = call::<PlaceInput>(&mut paper, order("sell", "limit", "2", Some("105")));
    assert_eq!(placed.working_orders[0].would_open, None);
    call::<PlaceInput>(&mut paper, order("sell", "market", "1", None));
    paper.on_trade(&print(3, 100));
    let read = TradeResult::of(paper.account(), 0, &[]);
    assert_eq!(read.working_orders[0].would_open.as_deref(), Some("1"));
}

/// C2: flatten takes a position and a resting order to nothing in one call;
/// reverse flips a long of 2 into a short of 2, and is refused while flat.
#[test]
fn the_position_calls_go_flat_and_flip() {
    let mut paper = marked();
    let refused = paper.execute(command::<ReverseInput>(json!({})).unwrap());
    assert_eq!(
        refused.refusal,
        Some(TradeRefusal::Ticket(NOTHING_TO_REVERSE.to_owned()))
    );

    call::<PlaceInput>(
        &mut paper,
        json!({ "side": "buy", "kind": "market", "quantity": "2" }),
    );
    paper.on_trade(&print(1, 100));
    let long = paper.position_summary().expect("long");
    let reversed = call::<ReverseInput>(&mut paper, json!({}));
    assert!(reversed.accepted);
    paper.on_trade(&print(2, 100));
    let short = paper.position_summary().expect("short");
    assert_ne!(short.side, long.side);
    assert_eq!(short.quantity, Decimal::from(2));

    call::<PlaceInput>(
        &mut paper,
        json!({ "side": "buy", "kind": "limit", "quantity": "1", "price": "95" }),
    );
    let flat = call::<FlattenInput>(&mut paper, json!({}));
    assert!(flat.accepted);
    assert!(flat.working_orders.is_empty());
    paper.on_trade(&print(3, 100));
    assert!(paper.is_flat(), "the exit filled at the next print");
}

/// The lock holds on the named path too: an order whose own stop risks more
/// than the budget is refused with the ticket's sentence before the venue.
#[test]
fn the_lock_refuses_a_named_order_over_the_budget() {
    let mut account = PaperAccount::with_trades_dir(PathBuf::new());
    account.set_symbol("WIN$N");
    let money = quantick_trading::InstrumentMoney {
        point_value: Decimal::new(20, 2),
        size_step: Decimal::ONE,
        min_size: Decimal::ONE,
        max_size: None,
        currency: quantick_trading::Currency::new("BRL").expect("BRL"),
        source: quantick_trading::MoneySource::Declared,
    };
    account.set_instrument_money([("WIN$N".to_owned(), money)].into_iter().collect());
    account.set_risk_settings(quantick_paper::risk_sizing::RiskSettings {
        basis: quantick_paper::risk_sizing::RiskBasis::Amount,
        amount: Decimal::from(100),
        amount_currency: None,
        percent: Decimal::ZERO,
    });
    let mut paper = TabPaper::new(account);
    paper.seed(&print(0, 140_000));
    let named = command::<PlaceInput>(json!({
        "side": "buy", "kind": "limit", "quantity": "10",
        "price": "139000", "stop_loss": "135000",
    }))
    .unwrap();
    // 4000 points x 0.20 x 10 = 8,000 BRL against a budget of 100.
    let TradeCommand::Place { intent } = named.clone() else {
        unreachable!("a placement states a place command")
    };
    let expected = paper.account.risk_refusal_for(&intent);
    let outcome = paper.execute(named);
    let Some(TradeRefusal::Ticket(sentence)) = outcome.refusal else {
        panic!("the lock refuses: {outcome:?}");
    };
    assert!(sentence.contains("8000 BRL"), "{sentence}");
    assert!(
        sentence.contains("set the trading lock to warn"),
        "{sentence}"
    );
    assert_eq!(Some(sentence), expected, "the ticket's own sentence");
    assert!(outcome.events.is_empty());
    assert!(paper.working_orders().is_empty() && paper.is_flat());
}

/// A close names the whole position or at most a positive quantity of it,
/// and cancel-all names nothing: the commands the card's buttons send.
#[test]
fn the_close_and_cancel_all_calls_state_the_cards_commands() {
    assert_eq!(
        command::<ClosePositionInput>(json!({})),
        Ok(TradeCommand::Close)
    );
    assert_eq!(
        command::<ClosePositionInput>(json!({ "quantity": " 1.5 " })),
        Ok(TradeCommand::ClosePartial {
            quantity: Decimal::new(15, 1)
        })
    );
    for quantity in ["0", "-1"] {
        assert_eq!(
            command::<ClosePositionInput>(json!({ "quantity": quantity })),
            Err(SessionError::input(CLOSE_QUANTITY_NOT_POSITIVE)),
            "{quantity}"
        );
    }
    assert!(
        command::<ClosePositionInput>(json!({ "quantity": "half" }))
            .is_err_and(|reason| reason.to_string().starts_with("quantity: "))
    );
    assert_eq!(
        command::<CancelAllInput>(json!({})),
        Ok(TradeCommand::CancelAll)
    );
}

/// What a protect call states on `paper`'s open position.
fn protect(paper: &TabPaper, input: Value) -> Result<TradeCommand, SessionError> {
    let input = serde_json::from_value::<ProtectInput>(input).expect("the input decodes");
    TradeCommand::try_from((input, &paper.account))
}

/// Protect moves the legs it names and keeps the others, as the card's
/// buttons do: a level sets a leg, `null` clears it, and break-even takes
/// the stop the desk offers, only while the position is in profit.
#[test]
fn protect_keeps_an_absent_leg_clears_a_null_one_and_waits_for_profit_to_breakeven() {
    let mut paper = marked();
    assert_eq!(
        protect(&paper, json!({ "stop_loss": "97" })),
        Err(SessionError::input(NOTHING_TO_PROTECT))
    );
    call::<PlaceInput>(
        &mut paper,
        json!({ "side": "buy", "kind": "market", "quantity": "2", "stop_loss": "95", "take_profit": "110" }),
    );
    paper.on_trade(&print(1, 100));
    let bracket = |stop: Option<i64>, target: Option<i64>| TradeCommand::SetBracket {
        stop_loss: stop.map(Decimal::from),
        take_profit: target.map(Decimal::from),
    };
    let rows = [
        (
            "a stop",
            json!({ "stop_loss": "97" }),
            Ok(bracket(Some(97), Some(110))),
        ),
        (
            "no target",
            json!({ "take_profit": null }),
            Ok(bracket(Some(95), None)),
        ),
        (
            "both legs",
            json!({ "stop_loss": "96", "take_profit": "120" }),
            Ok(bracket(Some(96), Some(120))),
        ),
        (
            "nothing",
            json!({}),
            Err(SessionError::input(NOTHING_TO_CHANGE)),
        ),
        (
            "break-even at the entry",
            json!({ "breakeven": true }),
            Err(SessionError::input(
                quantick_paper::desk::BREAKEVEN_NOT_IN_PROFIT,
            )),
        ),
        (
            "break-even and a stop",
            json!({ "breakeven": true, "stop_loss": "97" }),
            Err(SessionError::input(BREAKEVEN_OR_STOP)),
        ),
    ];
    for (name, input, expected) in rows {
        assert_eq!(protect(&paper, input), expected, "{name}");
    }
    assert!(
        protect(&paper, json!({ "stop_loss": "x" }))
            .is_err_and(|reason| reason.to_string().starts_with("stop_loss: "))
    );
    paper.on_trade(&print(2, 101));
    assert_eq!(
        protect(&paper, json!({ "breakeven": true })),
        Ok(bracket(Some(100), Some(110))),
        "in profit, the stop goes to the entry and the target stays"
    );
}

/// Every answer carries the position the call leaves, with its protection,
/// and none once flat.
#[test]
fn the_answer_reads_the_position_and_its_protection_back() {
    let mut paper = marked();
    let flat = call::<CancelAllInput>(&mut paper, json!({}));
    assert_eq!(flat.position, None);
    call::<PlaceInput>(
        &mut paper,
        json!({ "side": "sell", "kind": "market", "quantity": "2", "stop_loss": "105" }),
    );
    paper.on_trade(&print(1, 100));
    let outcome = paper.execute(protect(&paper, json!({ "take_profit": "90" })).unwrap());
    assert_eq!(outcome.refusal, None);
    let answer = TradeResult::of(&paper.account, paper.ruler_ticks(), &outcome.events);
    assert_eq!(
        answer.position,
        Some(PositionView {
            side: "sell".to_owned(),
            quantity: "2".to_owned(),
            average_entry_price: "100".to_owned(),
            stop_loss: Some("105".to_owned()),
            take_profit: Some("90".to_owned()),
            laddered: false,
            last_read: false,
        })
    );
    call::<ClosePositionInput>(&mut paper, json!({ "quantity": "1" }));
    paper.on_trade(&print(2, 100));
    let half = call::<CancelAllInput>(&mut paper, json!({}));
    assert_eq!(
        half.position.map(|position| position.quantity),
        Some("1".to_owned())
    );
}

/// A desk long 2 at 100 whose exits are two rungs: 95/110 and 97/120.
fn laddered() -> TabPaper {
    let mut paper = marked();
    let rung = |stop: i64, target: i64| quantick_trading::ExitPart {
        quantity: None,
        stop_loss: Some(Decimal::from(stop)),
        take_profit: Some(Decimal::from(target)),
    };
    let ladder = Bracket::ladder(&[rung(95, 110), rung(97, 120)]).expect("two rungs");
    let entry = OrderIntent::market(Side::Buy, Decimal::from(2)).with_bracket(ladder);
    let outcome = paper.execute(TradeCommand::Place {
        intent: Box::new(entry),
    });
    assert_eq!(outcome.refusal, None);
    paper.on_trade(&print(1, 100));
    let answer = TradeResult::of(&paper.account, paper.ruler_ticks(), &[]);
    assert!(
        answer
            .position
            .as_ref()
            .is_some_and(|position| position.laddered),
        "{answer:?}"
    );
    paper
}

/// Under a ladder there is no one level to keep: protect must name both
/// legs, which replace the rungs with one stop and target.
#[test]
fn protect_on_a_ladder_names_both_legs() {
    let paper = laddered();
    for keeps_one in [
        json!({ "stop_loss": "97" }),
        json!({ "take_profit": "120" }),
        json!({ "breakeven": true }),
    ] {
        assert_eq!(
            protect(&paper, keeps_one.clone()),
            Err(SessionError::input(LADDER_NAMES_BOTH)),
            "{keeps_one}"
        );
    }
    assert_eq!(
        protect(&paper, json!({ "stop_loss": "96", "take_profit": "120" })),
        Ok(TradeCommand::SetBracket {
            stop_loss: Some(Decimal::from(96)),
            take_profit: Some(Decimal::from(120)),
        })
    );
}

/// The card's presses state the protect call's input, so under a ladder a
/// one-leg ✕, `Set` or Breakeven is refused aloud and the rungs stay: a
/// press never rebuilds the bracket from the position's single levels.
#[test]
fn a_card_press_on_a_ladder_is_refused_and_keeps_the_rungs() {
    let mut paper = laddered();
    paper.on_trade(&print(2, 101));
    let rungs = paper.working_orders().to_vec();
    for press in [
        TradeCommand::protect_leg(true, None),
        TradeCommand::protect_leg(false, Some(Decimal::from(115))),
        TradeCommand::breakeven(),
    ] {
        let outcome = paper.execute(press.clone());
        assert_eq!(
            outcome.refusal,
            Some(TradeRefusal::Ticket(LADDER_NAMES_BOTH.to_owned())),
            "{press:?}"
        );
        assert!(outcome.events.is_empty(), "{press:?}");
        assert_eq!(paper.working_orders(), rungs.as_slice(), "{press:?}");
        assert!(
            paper
                .account
                .take_toast()
                .is_some_and(|toast| toast.ends_with(LADDER_NAMES_BOTH)),
            "{press:?}"
        );
    }
}

/// Flat, a press is refused aloud with the protect call's sentence.
#[test]
fn a_card_press_while_flat_is_refused_aloud() {
    let mut paper = marked();
    let outcome = paper.execute(TradeCommand::breakeven());
    assert_eq!(
        outcome.refusal,
        Some(TradeRefusal::Ticket(NOTHING_TO_PROTECT.to_owned()))
    );
    assert!(
        paper
            .account
            .take_toast()
            .is_some_and(|toast| toast.ends_with(NOTHING_TO_PROTECT))
    );
}

/// Without a ladder the card's press moves the leg it names and keeps the
/// other: Breakeven keeps the target, the target's ✕ keeps the stop.
#[test]
fn a_card_press_moves_its_leg_and_keeps_the_other() {
    let mut paper = marked();
    call::<PlaceInput>(
        &mut paper,
        json!({ "side": "buy", "kind": "market", "quantity": "1", "stop_loss": "95", "take_profit": "110" }),
    );
    paper.on_trade(&print(1, 100));
    paper.on_trade(&print(2, 102));
    let levels = |paper: &TabPaper| {
        let position = paper.account.venue().position().expect("still long");
        (position.stop_loss, position.take_profit)
    };
    let even = paper.execute(TradeCommand::breakeven());
    assert_eq!(even.refusal, None);
    assert_eq!(
        levels(&paper),
        (Some(Decimal::from(100)), Some(Decimal::from(110)))
    );
    let cleared = paper.execute(TradeCommand::protect_leg(false, None));
    assert_eq!(cleared.refusal, None);
    assert_eq!(levels(&paper), (Some(Decimal::from(100)), None));
}
