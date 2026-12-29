//! The session itself: its end, a restart, a lost link, a line that cannot be read, and
//! what a snapshot says.

use std::thread;

use quantick_plugin_protocol::{AccountName, Decimal, OrderSide, OrderStatus};

use super::stage::{Outcome, Stage, ensure};
use super::{Broker, BrokerRequest, Hold};
use crate::driver::Driver;
use crate::fake_core::FakeCore;
use crate::session::Goodbye;

pub(super) fn end_of_file_sends_nothing(core: &mut dyn Driver, broker: &mut dyn Broker) -> Outcome {
    leaves_the_broker_alone(core, broker, Goodbye::EndOfFile)
}

pub(super) fn shutdown_sends_nothing(core: &mut dyn Driver, broker: &mut dyn Broker) -> Outcome {
    leaves_the_broker_alone(core, broker, Goodbye::Shutdown)
}

/// Leave with a position, a resting order and unanswered entries.
fn leaves_the_broker_alone(
    core: &mut dyn Driver,
    broker: &mut dyn Broker,
    goodbye: Goodbye,
) -> Outcome {
    let mut stage = Stage::open(core, broker)?;
    stage.open_position()?;
    stage.resting(OrderSide::Buy, -10)?;
    stage.three_waiting_entries()?;
    // What the plugin sent before it was told to leave may still be on its way.
    stage.barrier()?;
    stage.listen(stage.quiet())?;
    let before = stage.broker.requests_received();
    stage.core.end(goodbye)?;
    stage.broker.hold(Hold::Orders, false);
    thread::sleep(stage.quiet());
    stage.unchanged(&before, "something after the core left")
}

pub(super) fn restart_keeps_ids(core: &mut FakeCore, broker: &mut dyn Broker) -> Outcome {
    let mut stage = Stage::open(core, broker)?;
    let first = stage.open_position()?;
    let ids = stage.protect("one")?;
    stage.place_entry("b")?;
    stage.broker.fill("b", Decimal::ONE, stage.price(-10));
    stage.order("b", OrderStatus::PartiallyFilled)?;
    let before = stage.broker.requests_received();

    stage.restart()?;
    let mut expected = vec![
        (first.as_str(), OrderStatus::Filled),
        ("b", OrderStatus::PartiallyFilled),
    ];
    expected.extend(ids.iter().map(|id| (id.as_str(), OrderStatus::Working)));
    stage.snapshot_names(&expected)?;
    stage.send(&stage.entry("b"))?;
    stage.nothing_since(&before, "an id repeated after a restart")?;
    stage.repeated("b", &[OrderStatus::PartiallyFilled])?;
    if stage.pairs() {
        stage.send(&stage.partly_repeated("one", "new-target"))?;
        let new = stage.answer("new-target")?.status;
        ensure(
            new == OrderStatus::Unknown,
            format!("after a restart 'new-target' must be unknown, and is {new:?}"),
        )?;
        stage.nothing_since(&before, "a set partly repeated after a restart")?;
    }
    let request = stage.cancel("b")?;
    stage.at_broker(&BrokerRequest::Cancel(Some("b".to_string())))?;
    stage.result(request, true)?;
    stage.barrier()?;
    let before = stage.broker.requests_received();
    stage.core.end(Goodbye::Shutdown)?;
    thread::sleep(stage.quiet());
    stage.unchanged(&before, "something for the protective set at shutdown")
}

pub(super) fn snapshot_lists_final_orders(core: &mut FakeCore, broker: &mut dyn Broker) -> Outcome {
    let mut stage = Stage::open(core, broker)?;
    let first = stage.open_position()?;
    stage.place_entry("b")?;
    let request = stage.cancel("b")?;
    stage.result(request, true)?;
    stage.place_entry("c")?;
    stage.protect("one")?;
    let (second, refused) = stage.set("two", stage.pairs());
    stage.send(&second)?;
    stage.refused(&refused[0])?;
    stage.snapshot_names(&[
        (first.as_str(), OrderStatus::Filled),
        ("b", OrderStatus::Cancelled),
        ("c", OrderStatus::Working),
        ("one-stop", OrderStatus::Working),
        ("two-stop", OrderStatus::Rejected),
    ])?;
    stage.send(&stage.close("d"))?;
    stage.order("d", OrderStatus::Working)?;
    stage.sold_while_position_lags("d")?;
    let request = stage.flatten()?;
    stage.flattened(request, false).map(drop)
}

pub(super) fn lost_link_is_said(core: &mut FakeCore, broker: &mut dyn Broker) -> Outcome {
    let mut stage = Stage::open(core, broker)?;
    stage.broker.hold(Hold::Orders, true);
    stage.send(&stage.entry("a"))?;
    stage.placed("a")?;
    stage.broker.link(false);
    stage.link(false)?;
    let (orders, position, complete) = stage.snapshot()?;
    ensure(!complete, "a snapshot without a link says complete: true")?;
    ensure(
        position.inferred,
        "the position without a link is not inferred",
    )?;
    ensure(position.net.is_none(), "a net without a link")?;
    // An incomplete snapshot may leave the order out; listed, it is unknown.
    let listed = orders.iter().find(|order| order.id.as_deref() == Some("a"));
    let status = listed.map(|order| order.status);
    ensure(
        matches!(status, None | Some(OrderStatus::Unknown)),
        format!("an unanswered order without a link is unknown, not {status:?}"),
    )?;
    stage.send(&stage.entry("a"))?;
    stage.repeated("a", &[OrderStatus::Unknown])?;
    // The link is back: whatever would be sent again has time to arrive.
    stage.broker.link(true);
    stage.link(true)?;
    stage.listen(stage.quiet())
}

pub(super) fn refused_line_is_answered(core: &mut FakeCore, broker: &mut dyn Broker) -> Outcome {
    let mut stage = Stage::open(core, broker)?;
    stage.place_entry("a")?;
    let before = stage.broker.requests_received();
    let (amend, flatten) = (stage.core.request(), stage.core.request());
    let symbol = stage.market.symbol.clone();
    let AccountName { login, server, .. } = stage.core.account().clone();
    let account = format!(r#"{{"login":{login},"server":"{server}","trade_mode":"demo"}}"#);
    // A price and a quantity as JSON numbers, and a line that names nothing.
    stage.send_line(&format!(
        r#"{{"type":"order_amend","account":{account},"request":{amend},"id":"a","price":5}}"#
    ))?;
    stage.result(amend, false)?;
    stage.send_line(&format!(
        r#"{{"type":"flatten","account":{account},"request":{flatten},"symbol":5}}"#
    ))?;
    stage.flattened(flatten, false)?;
    stage.send_line(&format!(
        r#"{{"type":"order_place","account":{account},"id":"b","symbol":"{symbol}","side":"buy","kind":"market","role":"entry","quantity":2}}"#
    ))?;
    stage.refused("b")?;
    stage.send_line("{}")?;
    stage.nothing_since(&before, "a refused line")?;
    stage.place_entry("c")
}
