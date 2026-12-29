//! Another account at the broker: rules 13 to 15.

use std::time::Instant;

use quantick_plugin_protocol::{OrderSide, OrderStatus};

use super::stage::{Outcome, Stage, ensure, report_on, status_in};
use super::{AccountChange, Broker, BrokerRequest, Hold};
use crate::driver::Driver;
use crate::session::Failure;

pub(super) fn account_change_refuses_requests(
    core: &mut dyn Driver,
    broker: &mut dyn Broker,
) -> Outcome {
    let mut stage = Stage::open(core, broker)?;
    for what in [AccountChange::Server, AccountChange::TradeMode] {
        let resting = stage.resting(OrderSide::Buy, -10)?;
        let waiting = stage.three_waiting_entries()?;
        stage.barrier()?;
        stage.listen(stage.quiet())?;
        let before = stage.broker.requests_received();
        stage.change_account_unseen(what, &[&resting])?;
        let stale = stage.core.enter(OrderSide::Buy, -10)?;
        let cancel = stage.core.cancel(&resting)?;
        let flatten = stage.core.flatten()?;
        let after = "a request for an earlier account";
        stage.nothing_since(&before, after)?;
        let sent = |id: &&String| before.contains(&BrokerRequest::Place(Some((*id).clone())));
        for id in waiting.iter().filter(|id| !sent(id)).chain([&stale]) {
            stage.order_refused_for_account(id)?;
        }
        stage.request_refused_for_account(cancel)?;
        let left = stage.flatten_stopped_for_account(flatten)?;
        ensure(
            status_in(&left, &resting) == Some(OrderStatus::Unknown),
            "the refused flatten did not name the resting order as unknown",
        )?;
        stage.unchanged(&before, after)?;
        stage.broker.hold(Hold::Orders, false);
        stage.known_position("on the new account")?;
        stage.resting(OrderSide::Buy, -10)?;
    }
    Ok(())
}

pub(super) fn account_change_stops_a_flatten(
    core: &mut dyn Driver,
    broker: &mut dyn Broker,
) -> Outcome {
    let mut stage = Stage::open(core, broker)?;
    for what in [AccountChange::Login, AccountChange::TradeMode] {
        if !stops_for(&mut stage, what)? {
            return Ok(());
        }
    }
    Ok(())
}

/// Change the account between two cancels of a flatten, and see it stop there.
/// `false` for a plugin that leaves the whole flatten to its venue.
fn stops_for(stage: &mut Stage<'_, dyn Driver + '_>, what: AccountChange) -> Result<bool, Failure> {
    stage.known_position("on this account")?;
    stage.open_position()?;
    let resting = [
        stage.resting(OrderSide::Buy, -10)?,
        stage.resting(OrderSide::Buy, -20)?,
    ];
    stage.broker.hold(Hold::CancelsAfterFirst, true);
    let before = stage.broker.requests_received().len();
    let begun = Instant::now();
    let request = stage.flatten()?;
    if stage.venue_flattens(before)? {
        return Ok(false);
    }
    for id in &resting {
        stage.at_broker(&BrokerRequest::Cancel(Some(id.clone())))?;
    }
    stage.wait_for("the first cancelled order", |message| {
        let mut reports = resting.iter().filter_map(|id| report_on(id, message));
        reports.find(|report| report.status == OrderStatus::Cancelled)
    })?;
    let cancel = stage.core.session().limits().cancel;
    let before = stage.broker.requests_received();
    stage.change_account_unseen(what, &[])?;
    // After its 2 s the close may be on its way, and then this shows nothing.
    if begun.elapsed() >= cancel {
        return Err(Failure::TooSlow);
    }
    let orders = stage.flatten_stopped_for_account(request)?;
    let said = resting.each_ref().map(|id| status_in(&orders, id));
    ensure(
        [OrderStatus::Cancelled, OrderStatus::Unknown]
            .iter()
            .all(|status| said.contains(&Some(*status))),
        format!("the stopped flatten must name one order cancelled and one unknown: {said:?}"),
    )?;
    // A flatten that only said it stopped would close when its 2 s are over.
    stage.listen(cancel.saturating_sub(begun.elapsed()))?;
    stage.nothing_since(&before, "what a stopped flatten still sent")?;
    stage.broker.hold(Hold::Cancels, false);
    Ok(true)
}
