//! Flattens and the position they leave: rules 6, 11 and 12.

use std::time::Instant;

use quantick_plugin_protocol::{
    Decimal, FlattenCancels, OrderReport, OrderRole, OrderSide, OrderStatus, PluginToHostMsg,
};

use super::stage::{
    Outcome, Stage, closes_for, ensure, flatten_id, is_flatten, is_foreign, report_on, status_in,
};
use super::{Broker, BrokerRequest, Hold};
use crate::driver::{Driver, ENTRY_SIZE};
use crate::fake_core::FakeCore;
use crate::session::Failure;

/// How often a scenario that stalled itself is tried.
const ATTEMPTS: usize = 3;

pub(super) fn flatten_passes_waiting_entries(
    core: &mut dyn Driver,
    broker: &mut dyn Broker,
) -> Outcome {
    let mut stage = Stage::open(core, broker)?;
    stage.open_position()?;
    let waiting = stage.three_waiting_entries()?;
    stage.flatten_while_held()?;
    stage.listen(stage.quiet())?;
    let received = stage.broker.requests_received();
    let later = received
        .iter()
        .skip_while(|request| !is_flatten(request) && !matches!(request, BrokerRequest::Cancel(_)))
        .any(|request| matches!(request, BrokerRequest::Place(_)) && !is_flatten(request));
    ensure(
        !later,
        "a queued order reached the broker after the flatten",
    )?;
    for id in &waiting {
        // One the broker had not answered may outlive the 2 s for its cancel.
        if !received.contains(&BrokerRequest::Place(Some(id.clone()))) {
            stage.dropped(id)?;
        }
    }
    Ok(())
}

pub(super) fn foreign_order_is_left_alone(
    core: &mut dyn Driver,
    broker: &mut dyn Broker,
) -> Outcome {
    let mut stage = Stage::open(core, broker)?;
    // Before the foreign order: a core may refuse entries while there is one.
    stage.open_position()?;
    let resting = stage.resting(OrderSide::Buy, -10)?;
    stage.broker.place_foreign();
    let listed = |orders: &[OrderReport]| orders.iter().any(is_foreign);
    stage.complete_snapshot("with the foreign order", |orders, _| listed(orders))?;
    stage.foreign_untouched()?;
    let left = stage.flatten_all()?;
    stage.order(&resting, OrderStatus::Cancelled)?;
    let (orders, _) = stage.complete_snapshot("after the flatten", |_, _| true)?;
    if stage.execution().flatten_cancels == FlattenCancels::All {
        return ensure(!listed(&orders), "the flatten left a foreign order");
    }
    ensure(listed(&orders), "the flatten reached a foreign order")?;
    ensure(listed(&left), "the flatten did not name the foreign order")?;
    stage.foreign_untouched()
}

pub(super) fn flatten_runs_once_per_request(
    core: &mut FakeCore,
    broker: &mut dyn Broker,
) -> Outcome {
    let mut stage = Stage::open(core, broker)?;
    stage.open_position()?;
    // The second arrives while the first may still be running.
    let request = stage.flatten()?;
    stage.send_flatten(request)?;
    stage.flattened(request, true)?;
    stage.barrier()?;
    stage.listen(stage.quiet())?;
    stage.closes(1)?;
    stage.net(Decimal::ZERO)?;
    stage.open_position()?;
    let before = stage.broker.requests_received();
    stage.send_flatten(request)?;
    stage.wait_for("the repeated flatten_result", |message| match message {
        PluginToHostMsg::FlattenResult { request: again, .. } if *again == request => Some(()),
        _ => None,
    })?;
    stage.nothing_since(&before, "a repeated flatten request")?;
    stage.flatten_all().map(drop)
}

pub(super) fn flatten_is_per_symbol(core: &mut dyn Driver, broker: &mut dyn Broker) -> Outcome {
    let mut stage = Stage::open(core, broker)?;
    let first = stage.market.symbol.clone();
    stage.open_position()?;
    stage.resting(OrderSide::Buy, -10)?;
    stage.broker.hold(Hold::Cancels, true);
    let running = stage.flatten()?;

    stage.market.symbol = stage.market.other.clone();
    stage.known_position("on the other symbol")?;
    stage.open_position()?;
    stage.flatten_all()?;
    stage.broker.hold(Hold::Cancels, false);
    stage.flattened(running, true)?;
    stage.position(&first, Decimal::ZERO)
}

/// The other symbol has a position, a working order, one the broker has not answered
/// and, at a plugin that queues, two not sent yet.
pub(super) fn flatten_leaves_the_orders_of_another_symbol(
    core: &mut dyn Driver,
    broker: &mut dyn Broker,
) -> Outcome {
    let mut stage = Stage::open(core, broker)?;
    let flattened = stage.market.symbol.clone();
    stage.open_position()?;

    let other = stage.market.other.clone();
    stage.market.symbol = other.clone();
    stage.known_position("on the other symbol")?;
    stage.open_position()?;
    let resting = stage.resting(OrderSide::Buy, -10)?;
    let mut kept = vec![resting.clone()];
    kept.extend(stage.three_waiting_entries()?);

    stage.market.symbol = flattened;
    stage.snapshot()?;
    stage.flatten_while_held()?;
    stage.barrier()?;
    stage.listen(stage.quiet())?;
    let received = stage.broker.requests_received();
    for id in &kept {
        let cancelled = received.contains(&BrokerRequest::Cancel(Some(id.clone())));
        ensure(
            !cancelled,
            format!("the flatten cancelled '{id}' of another symbol"),
        )?;
        let messages = stage.core.session().messages();
        let mut reports = messages.iter().filter_map(|message| report_on(id, message));
        ensure(
            !reports.any(|report| report.status.is_final()),
            format!("the flatten dropped '{id}' of another symbol"),
        )?;
    }
    for id in &kept {
        stage.order(id, OrderStatus::Working)?;
    }
    stage.market.symbol = other;
    stage.snapshot_names(&[(resting.as_str(), OrderStatus::Working)])?;
    stage.net(ENTRY_SIZE)
}

pub(super) fn flatten_buys_back_a_short(core: &mut dyn Driver, broker: &mut dyn Broker) -> Outcome {
    let mut stage = Stage::open(core, broker)?;
    stage.open_short()?;
    let request = stage.flatten()?;
    stage.flattened(request, true)?;
    stage.flat_after_the_flatten()
}

pub(super) fn flatten_closes_what_is_open_after_its_cancels(
    core: &mut dyn Driver,
    broker: &mut dyn Broker,
) -> Outcome {
    try_closing_after_cancels(core, broker, |stage, _| {
        Ok((stage.resting(OrderSide::Sell, 10)?, 10))
    })
}

pub(super) fn flatten_counts_the_fills_of_a_stop(
    core: &mut FakeCore,
    broker: &mut dyn Broker,
) -> Outcome {
    try_closing_after_cancels(core, broker, |stage, attempt| {
        Ok((stage.protect(&format!("one{attempt}"))?.remove(0), -50))
    })
}

pub(super) fn flatten_names_a_stop_still_live(
    core: &mut FakeCore,
    broker: &mut dyn Broker,
) -> Outcome {
    let mut stage = Stage::open(core, broker)?;
    stage.open_position()?;
    let stop = stage.protect("one")?.remove(0);
    stage.broker.hold(Hold::Cancels, true);
    let request = stage.flatten()?;
    if stage.venue_flattens(0)? {
        return Ok(());
    }
    let left = stage.flattened(request, true)?;
    ensure(
        left.iter().any(|order| order.id.as_ref() == Some(&stop)),
        "the flatten did not name the stop whose cancel is unanswered",
    )?;
    stage.net(Decimal::ZERO)
}

/// `sell` rests an order against the position and names the ticks it fills at.
fn try_closing_after_cancels<D: Driver + ?Sized>(
    core: &mut D,
    broker: &mut dyn Broker,
    sell: impl Fn(&mut Stage<'_, D>, usize) -> Result<(String, i64), Failure>,
) -> Outcome {
    let mut stage = Stage::open(core, broker)?;
    for attempt in 1..=ATTEMPTS {
        if stage.closes_after_its_cancels(attempt, &sell)? {
            return Ok(());
        }
    }
    Err(Failure::TooSlow)
}

pub(super) fn flatten_waits_two_seconds_for_its_cancels(
    core: &mut dyn Driver,
    broker: &mut dyn Broker,
) -> Outcome {
    let mut stage = Stage::open(core, broker)?;
    let wait = stage.core.session().limits().cancel;
    stage.open_position()?;
    let resting = stage.resting(OrderSide::Buy, -10)?;
    stage.broker.hold(Hold::Cancels, true);
    let begun = Instant::now();
    let mut pressed = vec![stage.flatten()?];
    if stage.venue_flattens(0)? {
        return Ok(());
    }
    // Pressed again until one closes. A wait that began again with each press would
    // never end, so a healthy plugin has `wait` twice over to spare. A press
    // the plugin handled before `wait` had passed replaced every one before it; on
    // a machine too slow for that, a plugin that replaces nothing is not caught.
    // Nor is, on any machine, a close less than one pause too early.
    let mut handled = 0;
    loop {
        stage.listen(wait.mul_f64(0.3))?;
        if stage.broker.requests_received().iter().any(is_flatten) {
            break;
        }
        if begun.elapsed() >= wait * 3 {
            stage.closes(1)?;
            return ensure(
                false,
                "the flatten began its wait again when it replaced another",
            );
        }
        pressed.push(stage.halt()?);
        stage.barrier()?;
        if begun.elapsed() < wait {
            handled = pressed.len() - 1;
        }
    }
    ensure(
        begun.elapsed() >= wait,
        "the flatten closed before its cancels were answered",
    )?;
    stage.closes(1)?;
    let received = stage.broker.requests_received();
    let closer = received.iter().find_map(closes_for).unwrap_or_default();
    let closer = pressed.iter().position(|r| r.to_string() == closer);
    let Some(closer) = closer.filter(|closer| *closer >= handled) else {
        return ensure(false, "a flatten closed after a later one replaced it");
    };
    for request in &pressed[..closer] {
        stage.flattened(*request, false)?;
    }
    let left = stage.flattened(pressed[closer], true)?;
    ensure(
        left.iter().any(|order| order.id.as_ref() == Some(&resting)),
        "the flatten did not name the order whose cancel is unanswered",
    )?;
    stage.listen(stage.quiet())?;
    stage.closes(1)?;
    stage.net(Decimal::ZERO)
}

pub(super) fn flatten_cancels_a_resting_close(
    core: &mut dyn Driver,
    broker: &mut dyn Broker,
) -> Outcome {
    let mut stage = Stage::open(core, broker)?;
    stage.open_position()?;
    stage.broker.hold(Hold::Closes, true);
    let request = stage.flatten()?;
    if stage.venue_flattens(0)? {
        return Ok(());
    }
    let left = stage.flattened(request, true)?;
    let id = flatten_id(request);
    ensure(
        left.iter().any(|order| order.id.as_ref() == Some(&id)),
        "the flatten did not name its resting close",
    )?;
    stage.broker.fill(&id, Decimal::ONE, stage.price(0));
    stage.net(Decimal::ONE)?;
    stage.broker.hold(Hold::Closes, false);
    let request = stage.halt()?;
    // The rest may be in the same order or, when the close was split, in another.
    stage.wait_until(
        "the broker to receive Cancel of the resting close",
        |broker| {
            let received = broker.requests_received();
            received.iter().any(|request| match request {
                BrokerRequest::Cancel(Some(other)) => other.starts_with(&id),
                _ => false,
            })
        },
    )?;
    stage.flattened(request, true)?;
    stage.net(Decimal::ZERO)
}

pub(super) fn flatten_order_keeps_its_id(
    core: &mut dyn Driver,
    broker: &mut dyn Broker,
) -> Outcome {
    let mut stage = Stage::open(core, broker)?;
    stage.open_position()?;
    let request = stage.flatten()?;
    let id = flatten_id(request);
    let report = stage.order(&id, OrderStatus::Filled)?;
    ensure(
        !report.own && report.role == Some(OrderRole::Close),
        format!("'{id}' must be own: false and role close: {report:?}"),
    )?;
    stage.flattened(request, true)?;
    stage.restart()?;
    stage.snapshot_names(&[(id.as_str(), OrderStatus::Filled)])
}

pub(super) fn unanswered_close_is_unknown(
    core: &mut dyn Driver,
    broker: &mut dyn Broker,
) -> Outcome {
    let mut stage = Stage::open(core, broker)?;
    stage.open_position()?;
    stage.broker.hold(Hold::Orders, true);
    let request = stage.flatten()?;
    let id = flatten_id(request);
    // Nothing settles whether an unanswered close counts as sent.
    let (_, left) = stage.flatten_result(request)?;
    let listed = left.iter().find(|order| order.id.as_ref() == Some(&id));
    let status = listed.map(|order| order.status);
    ensure(
        status == Some(OrderStatus::Unknown),
        format!("the unanswered '{id}' must be listed as unknown, and is {status:?}"),
    )?;
    stage.order(&id, OrderStatus::Unknown)?;
    stage.broker.hold(Hold::Orders, false);
    stage.order(&id, OrderStatus::Filled)?;
    stage.net(Decimal::ZERO)
}

pub(super) fn lagging_position_is_said(core: &mut dyn Driver, broker: &mut dyn Broker) -> Outcome {
    let mut stage = Stage::open(core, broker)?;
    stage.open_position()?;
    let sale = stage.resting(OrderSide::Sell, 10)?;
    stage.sold_while_position_lags(&sale)?;
    let request = stage.flatten()?;
    stage.flattened(request, false)?;
    stage.broker.hold(Hold::Position, false);
    stage.complete_snapshot("with the broker's position", |_, position| {
        !position.inferred
    })?;
    stage.flatten_all().map(drop)
}

/// Two flattens close together, the cancel of the first one's close unanswered.
pub(super) fn flatten_leaves_the_part_an_earlier_close_covers(
    core: &mut dyn Driver,
    broker: &mut dyn Broker,
) -> Outcome {
    let mut stage = Stage::open(core, broker)?;
    stage.open_position()?;
    let buy = stage.resting(OrderSide::Buy, -10)?;
    stage.broker.hold(Hold::Cancels, true);
    stage.broker.hold(Hold::Closes, true);
    let before = stage.broker.requests_received().len();
    let first = stage.flatten()?;
    if stage.venue_flattens(before)? {
        return Ok(());
    }
    let left = stage.flattened(first, true)?;
    let id = flatten_id(first);
    ensure(
        status_in(&left, &id).is_some(),
        "the flatten did not name its resting close",
    )?;
    // 2 are open and covered by the resting close, and 2 more are bought.
    stage.broker.fill(&buy, ENTRY_SIZE, stage.price(-10));
    stage.net(ENTRY_SIZE + ENTRY_SIZE)?;
    stage.broker.hold(Hold::Closes, false);
    let second = stage.halt()?;
    let (sent, left) = stage.flatten_result(second)?;
    // Half of the first close fills, and the rest of it ends without a fill.
    let before = stage.broker.requests_received();
    stage.broker.fill(&id, Decimal::ONE, stage.price(0));
    stage.broker.hold(Hold::Cancels, false);
    stage.nothing_since(&before, "a close nobody asked for")?;
    stage.left_after_the_flatten(Decimal::ONE)?;
    ensure(!sent, "a flatten that left a part out says sent: true")?;
    let named = status_in(&left, &id);
    ensure(
        named == Some(OrderStatus::Working),
        format!("the earlier close must be listed as Working, and is {named:?}"),
    )?;
    stage.flatten_all().map(drop)
}

/// The end of the first close is never known, and its 12 s pass.
pub(super) fn flatten_closes_what_an_old_close_left(
    core: &mut dyn Driver,
    broker: &mut dyn Broker,
) -> Outcome {
    let mut stage = Stage::open(core, broker)?;
    stage.open_position()?;
    stage.broker.hold(Hold::Orders, true);
    stage.broker.hold(Hold::Cancels, true);
    let first = stage.flatten()?;
    if stage.venue_flattens(0)? {
        return Ok(());
    }
    let seen = Instant::now();
    stage.flatten_result(first)?;
    stage.order(&flatten_id(first), OrderStatus::Unknown)?;
    let old = stage.core.session().limits().close;
    stage.listen(old.saturating_sub(seen.elapsed()))?;
    // Nothing went out by itself.
    stage.closes(1)?;
    let second = stage.halt()?;
    stage.closes(2)?;
    // The old close ends without a fill, and the new one fills.
    stage.broker.hold(Hold::Cancels, false);
    stage.broker.hold(Hold::Orders, false);
    stage.flattened(second, true)?;
    stage.flat_after_the_flatten()
}

pub(super) fn unknown_position_is_said(core: &mut dyn Driver, broker: &mut dyn Broker) -> Outcome {
    let mut stage = Stage::open(core, broker)?;
    stage.open_position()?;
    let resting = stage.resting(OrderSide::Buy, -10)?;
    stage.broker.hold(Hold::NoPosition, true);
    // A new process cannot tell what was open before the orders it is shown.
    stage.restart()?;
    stage.position_is_unknown()?;
    stage.broker.fill(&resting, Decimal::ONE, stage.price(-10));
    stage.order(&resting, OrderStatus::PartiallyFilled)?;
    stage.position_is_unknown()?;

    let before = stage.broker.requests_received().len();
    let request = stage.flatten()?;
    if stage.venue_flattens(before)? {
        return Ok(());
    }
    stage.flattened(request, false)?;
    let said = |message: &PluginToHostMsg| match message {
        PluginToHostMsg::FlattenResult {
            request: r, text, ..
        } if *r == request => text.clone(),
        _ => None,
    };
    let messages = stage.core.session().messages();
    let text = messages.iter().find_map(said);
    ensure(
        text.is_some(),
        "the flatten did not say why it closed nothing",
    )?;
    stage.order(&resting, OrderStatus::Cancelled)?;
    stage.listen(stage.quiet())?;
    let later = stage.broker.requests_received().split_off(before);
    ensure(
        !later.iter().any(is_flatten),
        "the flatten closed a position the plugin does not know",
    )?;
    stage.broker.hold(Hold::NoPosition, false);
    stage.net(ENTRY_SIZE + Decimal::ONE)?;
    stage.flatten_all().map(drop)
}

pub(super) fn lost_link_ends_a_position(core: &mut dyn Driver, broker: &mut dyn Broker) -> Outcome {
    let mut stage = Stage::open(core, broker)?;
    stage.open_position()?;
    let resting = stage.resting(OrderSide::Buy, -10)?;
    stage.broker.hold(Hold::NoPosition, true);
    stage.broker.link(false);
    stage.link(false)?;
    // The plugin misses this fill, and finds it only in the broker's list of orders.
    stage.broker.fill(&resting, Decimal::ONE, stage.price(-10));
    stage.broker.link(true);
    stage.link(true)?;
    let missed = |order: &OrderReport| order.filled == Decimal::ONE;
    let (_, position) = stage.complete_snapshot("with the missed fill", |orders, _| {
        orders.iter().any(missed)
    })?;
    let (open, net) = (ENTRY_SIZE + Decimal::ONE, position.net);
    ensure(
        net.is_none_or(|net| net == open),
        format!("after a lost link the position is {open} or unknown, not {net:?}"),
    )?;
    stage.broker.hold(Hold::NoPosition, false);
    stage.net(open)?;
    stage.flatten_all().map(drop)
}
