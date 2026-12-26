//! Orders, protective sets, cancels and amends: rules 1, 3, 4 and 8 to 10.

use quantick_plugin_protocol::{
    Decimal, EntryGate, HostToPluginMsg, OrderKind, OrderSide, OrderStatus, PluginToHostMsg,
    StopStyle,
};

use super::stage::{Outcome, Stage, ensure};
use super::{Broker, BrokerRequest, Hold};
use crate::driver::{Driver, ENTRY_SIZE};
use crate::fake_core::FakeCore;

pub(super) fn repeated_order_is_sent_once(core: &mut FakeCore, broker: &mut dyn Broker) -> Outcome {
    let mut stage = Stage::open(core, broker)?;
    let entry = stage.entry("a");
    stage.place_entry("a")?;
    stage.barrier()?;
    let before = stage.broker.requests_received();
    stage.send(&entry)?;
    stage.repeated("a", &[OrderStatus::Working])?;
    stage.nothing_since(&before, "a repeated id")?;

    stage.broker.fill("a", ENTRY_SIZE, stage.price(-1));
    stage.order("a", OrderStatus::Filled)?;
    stage.barrier()?;
    stage.send(&entry)?;
    stage.repeated("a", &[OrderStatus::Filled])?;
    stage.nothing_since(&before, "the id of a filled order")
}

pub(super) fn unanswered_order_is_never_rejected(
    core: &mut FakeCore,
    broker: &mut dyn Broker,
) -> Outcome {
    let mut stage = Stage::open(core, broker)?;
    let entry = stage.entry("a");
    stage.broker.hold(Hold::Orders, true);
    stage.send(&entry)?;
    stage.placed("a")?;
    stage.barrier()?;
    let before = stage.broker.requests_received();
    stage.send(&entry)?;
    // The broker has it: it may be live, so no final state is true.
    stage.repeated("a", &[OrderStatus::Queued, OrderStatus::Unknown])?;
    stage.nothing_since(&before, "the repeat of an unanswered id")?;
    stage.broker.hold(Hold::Orders, false);
    stage.order("a", OrderStatus::Working).map(drop)
}

pub(super) fn repeated_set_is_a_repeat_as_a_whole(
    core: &mut FakeCore,
    broker: &mut dyn Broker,
) -> Outcome {
    let mut stage = Stage::open(core, broker)?;
    stage.open_position()?;
    let ids = stage.protect("one")?;
    stage.barrier()?;
    let before = stage.broker.requests_received();
    let (set, _) = stage.set("one", stage.pairs());
    stage.send(&set)?;
    for id in &ids {
        stage.repeated(id, &[OrderStatus::Working])?;
    }
    stage.nothing_since(&before, "a repeated set")?;

    if !stage.pairs() {
        return Ok(());
    }
    for (new_id, repeated) in [("new-target", &ids[0]), ("new-stop", &ids[1])] {
        stage.send(&stage.partly_repeated("one", new_id))?;
        stage.repeated(repeated, &[OrderStatus::Working])?;
        stage.refused(new_id)?;
    }
    stage.nothing_since(&before, "a set that repeats one id")
}

pub(super) fn second_set_waits_for_a_live_one(
    core: &mut FakeCore,
    broker: &mut dyn Broker,
) -> Outcome {
    let mut stage = Stage::open(core, broker)?;
    stage.open_position()?;
    let first = stage.protect("one")?;
    stage.barrier()?;
    let before = stage.broker.requests_received();
    let (set, ids) = stage.set("two", stage.pairs());
    stage.send(&set)?;
    for id in &ids {
        stage.refused(id)?;
    }
    stage.nothing_since(&before, "a second set")?;
    for id in &first {
        // A venue may cancel the second of a linked pair itself.
        stage.cancel(id)?;
        stage.order(id, OrderStatus::Cancelled)?;
    }

    stage.broker.hold(Hold::Orders, true);
    let (set, ids) = stage.set("three", stage.pairs());
    stage.send(&set)?;
    for id in &ids {
        stage.placed(id)?;
    }
    stage.broker.link(false);
    stage.link(false)?;
    stage.broker.link(true);
    stage.link(true)?;
    let (set, ids) = stage.set("four", stage.pairs());
    stage.send(&set)?;
    stage.placed(&ids[0])?;
    // The link is back: whatever would be sent again has time to arrive.
    stage.listen(stage.quiet())
}

pub(super) fn cancel_passes_waiting_entries(
    core: &mut dyn Driver,
    broker: &mut dyn Broker,
) -> Outcome {
    let mut stage = Stage::open(core, broker)?;
    let resting = stage.resting(OrderSide::Buy, -10)?;
    let [first, second, third] = stage.three_waiting_entries()?;
    let request = stage.cancel(&resting)?;
    stage.at_broker(&BrokerRequest::Cancel(Some(resting.clone())))?;
    stage.result(request, true)?;
    stage.order(&resting, OrderStatus::Cancelled)?;

    stage.barrier()?;
    stage.listen(stage.quiet())?;
    let sent = BrokerRequest::Place(Some(third.clone()));
    if stage.broker.requests_received().contains(&sent) {
        // This plugin queues nothing, and its venue may cancel only what it answered.
        stage.broker.hold(Hold::Orders, false);
        stage.order(&third, OrderStatus::Working)?;
        let request = stage.cancel(&third)?;
        stage.result(request, true)?;
        return stage.dropped(&third);
    }
    let request = stage.cancel(&third)?;
    stage.result(request, true)?;
    stage.dropped(&third)?;
    let before = stage.broker.requests_received().len();
    stage.broker.hold(Hold::Orders, false);
    for id in [&first, &second] {
        stage.order(id, OrderStatus::Working)?;
    }
    stage.listen(stage.quiet())?;
    let later = stage.broker.requests_received().split_off(before);
    ensure(
        !later.contains(&sent),
        "a cancelled order reached the broker later",
    )
}

pub(super) fn closes_are_never_queued(core: &mut FakeCore, broker: &mut dyn Broker) -> Outcome {
    let mut stage = Stage::open(core, broker)?;
    stage.open_position()?;
    let waiting = stage.three_waiting_entries()?;
    stage.send(&stage.close("c"))?;
    stage.placed("c")?;
    stage.broker.hold(Hold::Orders, false);
    for id in waiting.iter().map(String::as_str).chain(["c"]) {
        stage.order(id, OrderStatus::Working)?;
    }

    stage.broker.link(false);
    stage.link(false)?;
    let before = stage.broker.requests_received();
    stage.send(&stage.close("d"))?;
    stage.refused("d")?;
    let request = stage.flatten()?;
    stage.flattened(request, false)?;
    stage.broker.link(true);
    stage.link(true)?;
    stage.nothing_since(&before, "an exit refused without a link")
}

pub(super) fn blocked_entries_keep_exits(core: &mut FakeCore, broker: &mut dyn Broker) -> Outcome {
    let mut stage = Stage::open(core, broker)?;
    stage.open_position()?;
    stage.place_entry("b")?;
    stage.broker.block_entries();
    stage.wait_for("entries: blocked", |message| match message {
        PluginToHostMsg::ExecStatus {
            entries: EntryGate::Blocked,
            ..
        } => Some(()),
        _ => None,
    })?;
    let before = stage.broker.requests_received();
    stage.send(&stage.entry("c"))?;
    stage.refused("c")?;
    stage.send(&stage.entry("b"))?;
    stage.repeated("b", &[OrderStatus::Working])?;
    stage.nothing_since(&before, "a blocked entry or a repeat")?;

    let request = stage.amend("b", Some(-11), None)?;
    stage.result(request, true)?;
    stage.at_broker(&BrokerRequest::Amend(Some("b".to_string())))?;
    stage.protect("one")?;
    stage.send(&stage.close("d"))?;
    stage.order("d", OrderStatus::Working)?;
    let request = stage.cancel("b")?;
    stage.result(request, true)?;
    stage.order("b", OrderStatus::Cancelled)?;
    stage.flatten_all().map(drop)
}

pub(super) fn amend_keeps_omitted_prices(core: &mut FakeCore, broker: &mut dyn Broker) -> Outcome {
    let mut stage = Stage::open(core, broker)?;
    // Only a stop with a limit has two prices, so only there can one be omitted.
    let two_prices = stage.execution().stops == StopStyle::Limit;
    let (request, old, moved, kept) = if two_prices {
        let mut entry = stage.entry("a");
        if let HostToPluginMsg::OrderPlace(order) = &mut entry {
            order.kind = OrderKind::Stop;
            order.price = None;
            order.stop_price = Some(stage.price(100));
            order.stop_limit = Some(stage.price(110));
        }
        stage.send(&entry)?;
        stage.order("a", OrderStatus::Working)?;
        let request = stage.amend("a", None, Some(101))?;
        let old = (Some(stage.price(100)), Some(stage.price(110)));
        (request, old, Some(stage.price(101)), old.1)
    } else {
        stage.place_entry("a")?;
        let request = stage.amend("a", Some(-11), None)?;
        let old = (None, Some(stage.price(-10)));
        (request, old, None, Some(stage.price(-11)))
    };
    stage.result(request, true)?;
    let report = stage.wait_for("a report with the new price", |message| match message {
        PluginToHostMsg::OrderReport(report)
            if report.id.as_deref() == Some("a") && (report.stop_price, report.price) != old =>
        {
            Some(report.clone())
        }
        _ => None,
    })?;
    ensure(
        (report.stop_price, report.price, report.quantity) == (moved, kept, ENTRY_SIZE),
        format!(
            "the amend must leave stop {moved:?} and limit {kept:?}, and left {:?} and {:?}",
            report.stop_price, report.price
        ),
    )?;

    let before = stage.broker.requests_received();
    let request = stage.amend("a", None, None)?;
    stage.result(request, false)?;
    stage.nothing_since(&before, "an amend without a price")
}

pub(super) fn linked_exits_match_the_declaration(
    core: &mut FakeCore,
    broker: &mut dyn Broker,
) -> Outcome {
    let mut stage = Stage::open(core, broker)?;
    stage.open_position()?;
    if stage.pairs() {
        let ids = stage.protect("one")?;
        stage.broker.fill(&ids[1], ENTRY_SIZE, stage.price(40));
        stage.order(&ids[1], OrderStatus::Filled)?;
        stage.order(&ids[0], OrderStatus::Cancelled)?;
        return stage.net(Decimal::ZERO);
    }
    let before = stage.broker.requests_received();
    let (pair, ids) = stage.set("one", true);
    stage.send(&pair)?;
    for id in &ids {
        stage.refused(id)?;
    }
    stage.nothing_since(&before, "a pair the plugin cannot link")
}
