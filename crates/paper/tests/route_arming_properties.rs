#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! The route's arming over any sequence of presses, requests, notices and
//! fact changes: REAL arms only after a press held for the whole hold, and
//! an agent arms nothing.

use proptest::prelude::*;
use quantick_paper::route::{
    AccountKey, AccountRoute, Actor, HOLD_TO_ARM_MS, Leave, Refusal, Route, RouteChange, RouteFacts,
};
use quantick_trading::{AccountFacts, MarginMode, TradeMode, VenueNotice};

/// The terminal's account, by login: the same server, so two logins are two
/// accounts.
fn key(login: u64) -> AccountKey {
    AccountKey::of(&AccountFacts {
        login,
        server: "Broker-Live".into(),
        company: "Broker".into(),
        trade_mode: TradeMode::Real,
        margin_mode: MarginMode::Netting,
        balance: None,
        currency: "USD".into(),
    })
}

/// What the host reads at one moment, over every combination the route looks
/// at.
fn facts() -> impl Strategy<Value = RouteFacts> {
    (
        any::<bool>(),
        any::<bool>(),
        prop::option::of(prop_oneof![Just(Route::Demo), Just(Route::Real)]),
        prop::option::of(1_u64..=2),
        any::<bool>(),
        any::<bool>(),
    )
        .prop_map(
            |(broker_enabled, source_routes, account, login, link_up, exposure)| RouteFacts {
                broker_enabled,
                source_routes,
                account,
                account_key: login.map(key),
                link_up,
                exposure,
            },
        )
}

/// Facts under which REAL could arm, so a held press has something to
/// complete on; most steps read these, the rest read anything.
fn armable() -> impl Strategy<Value = RouteFacts> {
    any::<bool>().prop_map(|exposure| RouteFacts {
        broker_enabled: true,
        source_routes: true,
        account: Some(Route::Real),
        account_key: Some(key(1)),
        link_up: true,
        exposure,
    })
}

fn actor() -> impl Strategy<Value = Actor> {
    prop_oneof![Just(Actor::Trader), Just(Actor::Agent)]
}

fn route() -> impl Strategy<Value = Route> {
    prop_oneof![Just(Route::Sim), Just(Route::Demo), Just(Route::Real)]
}

fn leave() -> impl Strategy<Value = Option<Leave>> {
    prop::option::of(prop_oneof![
        Just(Leave::FlattenFirst),
        Just(Leave::LeaveAtBroker)
    ])
}

#[derive(Debug, Clone, Copy)]
enum Op {
    Request(Route, Actor, Option<Leave>),
    SelectDemo(Actor),
    SelectSim(Option<Leave>),
    HoldStart,
    HoldUpdate,
    HoldRelease,
    HoldCancel,
    Observe,
    LinkLost,
    AccountChanged,
    AccountRefused,
    LinkRestored,
    HomeStoppedRouting,
    CancelLeave,
}

fn op() -> impl Strategy<Value = Op> {
    prop_oneof![
        (route(), actor(), leave())
            .prop_map(|(route, actor, leave)| Op::Request(route, actor, leave)),
        actor().prop_map(Op::SelectDemo),
        leave().prop_map(Op::SelectSim),
        Just(Op::HoldStart),
        Just(Op::HoldUpdate),
        Just(Op::HoldRelease),
        Just(Op::HoldCancel),
        Just(Op::Observe),
        Just(Op::LinkLost),
        Just(Op::AccountChanged),
        Just(Op::AccountRefused),
        Just(Op::LinkRestored),
        Just(Op::HomeStoppedRouting),
        Just(Op::CancelLeave),
    ]
}

/// One step of the sequence: the facts the host read, the time it is, and
/// what happens.
fn step() -> impl Strategy<Value = (RouteFacts, i64, Op)> {
    (
        prop_oneof![3 => armable(), 1 => facts()],
        0_i64..=1_500,
        op(),
    )
}

/// What an op did to the route, as the host would see it.
enum Outcome {
    Change(RouteChange),
    Asked(Result<RouteChange, Refusal>),
    Pressed(Result<(), Refusal>),
    Nothing,
}

fn apply(route: &mut AccountRoute, facts: &RouteFacts, now: i64, op: Op) -> Outcome {
    match op {
        Op::Request(wanted, actor, leave) => {
            Outcome::Asked(route.request(wanted, actor, facts, leave))
        }
        Op::SelectDemo(actor) => Outcome::Asked(route.select_demo(actor, facts)),
        Op::SelectSim(leave) => Outcome::Asked(route.select_sim(facts, leave)),
        Op::HoldStart => Outcome::Pressed(route.hold_start(now, facts)),
        Op::HoldUpdate => Outcome::Change(route.hold_update(now, facts)),
        Op::HoldRelease => Outcome::Change(route.hold_release(now, facts)),
        Op::HoldCancel => {
            route.hold_cancel();
            Outcome::Nothing
        }
        Op::Observe => Outcome::Change(route.observe(facts, now)),
        Op::LinkLost => Outcome::Change(route.on_notice(&VenueNotice::LinkLost, now)),
        Op::AccountChanged => Outcome::Change(route.on_notice(&VenueNotice::AccountChanged, now)),
        Op::AccountRefused => {
            Outcome::Change(route.on_notice(&VenueNotice::AccountRefused("refused"), now))
        }
        Op::LinkRestored => Outcome::Change(route.on_notice(&VenueNotice::LinkRestored, now)),
        Op::HomeStoppedRouting => Outcome::Change(route.home_stopped_routing(now)),
        Op::CancelLeave => {
            route.cancel_leave();
            Outcome::Nothing
        }
    }
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(256))]

    /// Whatever the sequence, REAL arms only through a hold: the press began
    /// at least [`HOLD_TO_ARM_MS`] before the update or release that armed
    /// it, and no named request, other press or notice ever arms it.
    #[test]
    fn real_arms_only_by_a_held_press(steps in prop::collection::vec(step(), 1..60)) {
        let mut route = AccountRoute::new();
        let (mut now, mut pressed_at) = (0_i64, None::<i64>);
        for (facts, dt, op) in steps {
            now += dt;
            let before = route.route();
            let outcome = apply(&mut route, &facts, now, op);
            // A press the facts refuse holds nothing new and leaves an
            // earlier press as it was.
            if matches!(
                (op, &outcome),
                (Op::HoldStart, Outcome::Pressed(Ok(()))),
            ) && before != Route::Real
            {
                pressed_at = Some(now);
            }
            if matches!(op, Op::HoldCancel) {
                pressed_at = None;
            }
            let armed_real = route.route() == Route::Real && before != Route::Real;
            if armed_real {
                prop_assert!(
                    matches!(op, Op::HoldUpdate | Op::HoldRelease),
                    "{op:?} armed REAL",
                );
                prop_assert!(
                    matches!(&outcome, Outcome::Change(RouteChange::ToBroker(Route::Real))),
                    "REAL armed without telling the host",
                );
                let held = pressed_at.map(|start| now.saturating_sub(start));
                prop_assert!(
                    held.is_some_and(|ms| ms >= HOLD_TO_ARM_MS),
                    "armed after a hold of {held:?} ms",
                );
                pressed_at = None;
            }
            // A named ask for REAL never arms it, whoever asks.
            if let (Op::Request(Route::Real, actor, _), Outcome::Asked(asked)) = (op, &outcome) {
                let refusal = match actor {
                    Actor::Agent => Refusal::AgentCannotArm,
                    Actor::Trader => Refusal::RealNeedsHold,
                };
                prop_assert_eq!(asked, &Err(refusal));
            }
        }
    }

    /// Whatever the sequence, an agent arms no broker route: its asks for
    /// DEMO or REAL are refused and move nothing, and no route is armed in a
    /// step the trader did not take.
    #[test]
    fn an_agent_never_arms_a_route(steps in prop::collection::vec(step(), 1..60)) {
        let mut route = AccountRoute::new();
        let mut now = 0_i64;
        for (facts, dt, op) in steps {
            now += dt;
            let before = route.route();
            let outcome = apply(&mut route, &facts, now, op);
            let agent_ask = match op {
                Op::Request(wanted, Actor::Agent, _) => wanted.is_broker(),
                Op::SelectDemo(Actor::Agent) => true,
                _ => false,
            };
            if agent_ask {
                prop_assert!(
                    matches!(&outcome, Outcome::Asked(Err(Refusal::AgentCannotArm))),
                    "an agent's ask for a broker route was not refused",
                );
                prop_assert_eq!(route.route(), before, "the refused ask moved the route");
            }
            let newly_armed = route.route().is_broker() && !before.is_broker();
            if newly_armed {
                let by_trader = matches!(
                    op,
                    Op::Request(Route::Demo, Actor::Trader, _)
                        | Op::SelectDemo(Actor::Trader)
                        | Op::HoldUpdate
                        | Op::HoldRelease
                );
                prop_assert!(by_trader, "{op:?} armed {:?}", route.route());
            }
        }
    }
}
