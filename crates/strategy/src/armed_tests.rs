use super::*;
use crate::force::ForceParams;
use crate::region::Region;
use crate::trigger::{ForceTrigger, Signal, TriggerContext};
use quantick_engine::test_support::dec;
use quantick_trading::{Command, VenueEvent};

fn bar(open: &str, close: &str) -> Bar {
    let open = dec(open);
    let close = dec(close);
    Bar {
        open_time: 0,
        close_time: 0,
        open,
        high: open.max(close) + Decimal::ONE,
        low: open.min(close) - Decimal::ONE,
        close,
        buy_volume: Decimal::ONE,
        sell_volume: Decimal::ONE,
        trade_count: 2,
    }
}

/// A bar whose shadows reach past its body, so a fixture can put the
/// wick inside the region and the body outside it — the shape the whole
/// rule turns on.
fn wicked(open: &str, close: &str, high: &str, low: &str) -> Bar {
    Bar {
        open_time: 0,
        close_time: 0,
        open: dec(open),
        high: dec(high),
        low: dec(low),
        close: dec(close),
        buy_volume: Decimal::ONE,
        sell_volume: Decimal::ONE,
        trade_count: 2,
    }
}

fn params(side: Side) -> StrategyParams {
    StrategyParams {
        side,
        quantity: Decimal::ONE,
        tp_mult: Decimal::ONE,
        sl_mult: Decimal::ONE,
        rearm: Rearm::OneShot,
        on_break: BreakPolicy::Ignore,
        execution: Execution::Paper,
        bracket: None,
    }
}

fn force_instance(side: Side) -> ArmedStrategy {
    ArmedStrategy::new(
        params(side),
        Box::new(ForceTrigger::new(ForceParams {
            window: 3,
            min_factor: dec("1.5"),
            max_factor: dec("2.5"),
            min_range: Decimal::ZERO,
        })),
    )
}

/// Warm the 3-bar window with two body-1 bars, then close a body-4 buy
/// force bar (ratio 2) at `close`.
fn warm_then_force(instance: &mut ArmedStrategy, region: &Region) -> Vec<Command> {
    assert!(
        instance
            .on_closed_bar(&bar("100", "101"), region, true, true)
            .is_empty()
    );
    assert!(
        instance
            .on_closed_bar(&bar("101", "102"), region, true, true)
            .is_empty()
    );
    instance.on_closed_bar(&bar("102", "106"), region, true, true)
}

#[test]
fn a_force_bar_inside_the_region_fires_a_bracketed_market_order() {
    let region = Region::new(dec("100"), dec("110"));
    let mut instance = force_instance(Side::Buy);
    let commands = warm_then_force(&mut instance, &region);
    // Close 106, range 6 (high 107, low 101): TP 112, SL 100.
    assert_eq!(
        commands,
        vec![Command::PlaceMarket {
            side: Side::Buy,
            quantity: Decimal::ONE,
            bracket: Bracket::whole(Some(dec("100")), Some(dec("112"))),
        }]
    );
    assert_eq!(
        instance.state(),
        &ArmedState::Fired {
            order_id: None,
            retest: false
        }
    );
}

#[test]
fn a_sell_instance_projects_the_mirror_bracket() {
    let region = Region::new(dec("90"), dec("110"));
    let mut instance = force_instance(Side::Sell);
    instance.on_closed_bar(&bar("100", "99"), &region, true, true);
    instance.on_closed_bar(&bar("99", "98"), &region, true, true);
    let commands = instance.on_closed_bar(&bar("98", "94"), &region, true, true);
    // Close 94, range 6 (high 99, low 93): TP 88, SL 100.
    assert_eq!(
        commands,
        vec![Command::PlaceMarket {
            side: Side::Sell,
            quantity: Decimal::ONE,
            bracket: Bracket::whole(Some(dec("100")), Some(dec("88"))),
        }]
    );
}

#[test]
fn every_gate_holds_fire_on_its_own() {
    // Wrong side: a buy force bar does nothing for a sell instance.
    let region = Region::new(dec("100"), dec("110"));
    let mut instance = force_instance(Side::Sell);
    assert!(warm_then_force(&mut instance, &region).is_empty());
    assert_eq!(instance.state(), &ArmedState::Armed);

    // Closed away from the region: the buy force bar closes at 106,
    // below a band sitting at 110–120, so it never reached it.
    let above_region = Region::new(dec("110"), dec("120"));
    let mut instance = force_instance(Side::Buy);
    assert!(warm_then_force(&mut instance, &above_region).is_empty());
    assert_eq!(
        instance.status_line(),
        "armed · trigger held: closed outside region"
    );

    // Past the edge without crossing it: the same bar opens at 102,
    // already above a band sitting at 90–100. Two different holds, two
    // different sentences — asserted here so neither can drift into
    // the other's wording unnoticed.
    let low_region = Region::new(dec("90"), dec("100"));
    let mut instance = force_instance(Side::Buy);
    assert!(warm_then_force(&mut instance, &low_region).is_empty());
    assert_eq!(
        instance.status_line(),
        "armed · trigger held: the body never cut the region"
    );

    // Region no longer active in time.
    let mut instance = force_instance(Side::Buy);
    instance.on_closed_bar(&bar("100", "101"), &region, true, true);
    instance.on_closed_bar(&bar("101", "102"), &region, true, true);
    assert!(
        instance
            .on_closed_bar(&bar("102", "106"), &region, false, true)
            .is_empty()
    );

    // Account not flat — the gate the simulator's single netted
    // position still requires.
    let mut instance = force_instance(Side::Buy);
    instance.on_closed_bar(&bar("100", "101"), &region, true, true);
    instance.on_closed_bar(&bar("101", "102"), &region, true, true);
    assert!(
        instance
            .on_closed_bar(&bar("102", "106"), &region, true, false)
            .is_empty()
    );

    // Disarmed instances keep their window warm but never fire.
    let mut instance = force_instance(Side::Buy);
    let _ = instance.disarm(DisarmReason::User);
    assert!(warm_then_force(&mut instance, &region).is_empty());
    instance.rearm();
    // The window is already warm: the next force bar fires immediately.
    let commands = instance.on_closed_bar(&bar("102", "107.5"), &region, true, true);
    assert_eq!(
        commands.len(),
        1,
        "re-armed instance fires on a warm window"
    );
}

#[test]
fn the_operation_walks_fired_filled_flat_and_one_shot_ends_done() {
    let region = Region::new(dec("100"), dec("110"));
    let mut instance = force_instance(Side::Buy);
    warm_then_force(&mut instance, &region);

    let order = quantick_trading::Order {
        id: OrderId(7),
        side: Side::Buy,
        kind: quantick_trading::EntryKind::Market,
        price: None,
        quantity: Decimal::ONE,
        bracket: Bracket::none(),
        cancel_at: None,
        flat_only: false,
        placed_ms: 0,
        role: quantick_trading::OrderRole::Entry,
        oco: None,
        reduce_only: false,
        origin: None,
    };
    let _ = instance.on_sim_events(&[VenueEvent::Placed(order.clone())]);
    assert_eq!(
        instance.state(),
        &ArmedState::Fired {
            order_id: Some(OrderId(7)),
            retest: false
        }
    );

    // A fill for some *other* order must not advance the machine.
    let foreign_fill = quantick_trading::Fill {
        timestamp_ms: 1,
        agg_id: 10,
        side: Side::Buy,
        price: dec("106"),
        quantity: Decimal::ONE,
        role: quantick_trading::FillRole::Entry(OrderId(99)),
    };
    let _ = instance.on_sim_events(&[VenueEvent::Filled(foreign_fill)]);
    assert!(matches!(instance.state(), ArmedState::Fired { .. }));

    let fill = quantick_trading::Fill {
        role: quantick_trading::FillRole::Entry(OrderId(7)),
        ..foreign_fill
    };
    let _ = instance.on_sim_events(&[VenueEvent::Filled(fill)]);
    assert_eq!(instance.state(), &ArmedState::InPosition);

    // Account flat again on the next closed bar: one shot → done, and
    // even a fresh force bar in region does not fire.
    let commands = instance.on_closed_bar(&bar("106", "111"), &region, true, true);
    assert!(commands.is_empty());
    assert_eq!(instance.state(), &ArmedState::Done);
}

#[test]
fn auto_rearm_goes_straight_back_to_armed_and_may_refire() {
    let region = Region::new(dec("100"), dec("120"));
    let mut instance = ArmedStrategy::new(
        StrategyParams {
            rearm: Rearm::Auto,
            ..params(Side::Buy)
        },
        Box::new(ForceTrigger::new(ForceParams {
            window: 3,
            min_factor: dec("1.5"),
            max_factor: dec("2.5"),
            min_range: Decimal::ZERO,
        })),
    );
    warm_then_force(&mut instance, &region);
    let _ = instance.on_sim_events(&[VenueEvent::Placed(quantick_trading::Order {
        id: OrderId(1),
        side: Side::Buy,
        kind: quantick_trading::EntryKind::Market,
        price: None,
        quantity: Decimal::ONE,
        bracket: Bracket::none(),
        cancel_at: None,
        flat_only: false,
        placed_ms: 0,
        role: quantick_trading::OrderRole::Entry,
        oco: None,
        reduce_only: false,
        origin: None,
    })]);
    let _ = instance.on_sim_events(&[VenueEvent::Filled(quantick_trading::Fill {
        timestamp_ms: 1,
        agg_id: 10,
        side: Side::Buy,
        price: dec("106"),
        quantity: Decimal::ONE,
        role: quantick_trading::FillRole::Entry(OrderId(1)),
    })]);
    assert_eq!(instance.state(), &ArmedState::InPosition);

    // Flat again, and the very completion bar is itself a force bar in
    // region: bodies 1, 4 then 8 over window 3 → avg 13/3, ratio 24/13
    // ≈ 1.85 → force. The instance re-arms and fires on the same bar.
    let commands = instance.on_closed_bar(&bar("106", "114"), &region, true, true);
    assert_eq!(commands.len(), 1, "auto re-arm fires on the completion bar");
}

#[test]
fn a_rejected_entry_disarms_with_the_simulators_reason() {
    let region = Region::new(dec("100"), dec("110"));
    let mut instance = force_instance(Side::Buy);
    warm_then_force(&mut instance, &region);
    let _ = instance.on_sim_events(&[VenueEvent::Rejected(RejectReason::NoMarketPrice)]);
    assert_eq!(
        instance.state(),
        &ArmedState::Disarmed {
            reason: DisarmReason::EntryRejected(RejectReason::NoMarketPrice)
        }
    );
}

#[test]
fn a_swept_pending_entry_disarms_instead_of_waiting_forever() {
    let region = Region::new(dec("100"), dec("110"));
    let mut instance = force_instance(Side::Buy);
    warm_then_force(&mut instance, &region);
    let order = quantick_trading::Order {
        id: OrderId(3),
        side: Side::Buy,
        kind: quantick_trading::EntryKind::Market,
        price: None,
        quantity: Decimal::ONE,
        bracket: Bracket::none(),
        cancel_at: None,
        flat_only: false,
        placed_ms: 0,
        role: quantick_trading::OrderRole::Entry,
        oco: None,
        reduce_only: false,
        origin: None,
    };
    let _ = instance.on_sim_events(&[VenueEvent::Placed(order.clone())]);
    let _ = instance.on_sim_events(&[VenueEvent::Cancelled {
        order,
        reason: quantick_trading::CancelReason::Flatten,
    }]);
    assert_eq!(
        instance.state(),
        &ArmedState::Disarmed {
            reason: DisarmReason::EntryCancelled
        }
    );
}

#[test]
fn rearm_never_interrupts_a_live_operation() {
    let region = Region::new(dec("100"), dec("110"));
    let mut instance = force_instance(Side::Buy);
    warm_then_force(&mut instance, &region);
    instance.rearm();
    assert!(
        matches!(instance.state(), ArmedState::Fired { .. }),
        "rearm over a fired instance must be a no-op"
    );
}

#[test]
fn zero_multipliers_mean_no_leg_and_never_block_the_fire() {
    let region = Region::new(dec("100"), dec("110"));
    let mut instance = ArmedStrategy::new(
        StrategyParams {
            tp_mult: Decimal::ZERO,
            sl_mult: Decimal::ZERO,
            ..params(Side::Buy)
        },
        Box::new(ForceTrigger::new(ForceParams {
            window: 3,
            min_factor: dec("1.5"),
            max_factor: dec("2.5"),
            min_range: Decimal::ZERO,
        })),
    );
    let commands = warm_then_force(&mut instance, &region);
    assert_eq!(
        commands,
        vec![Command::PlaceMarket {
            side: Side::Buy,
            quantity: Decimal::ONE,
            bracket: Bracket::none(),
        }]
    );
}

/// The trigger port accepts a second implementation — the docking test.
#[test]
fn a_fake_trigger_docks_and_drives_the_same_machine() {
    struct EveryBar;
    impl Trigger for EveryBar {
        fn on_closed_bar(&mut self, cx: &TriggerContext<'_>) -> Option<Signal> {
            Some(Signal {
                side: Side::Buy,
                reference: cx.bar.close,
                projection: Decimal::ONE,
                entry: Default::default(),
            })
        }
        fn status(&self) -> String {
            "always".to_owned()
        }
        fn refusal(&self) -> Option<&'static str> {
            // Fires on every bar, so it never declines one.
            None
        }
    }
    let region = Region::new(dec("100"), dec("110"));
    let mut instance = ArmedStrategy::new(params(Side::Buy), Box::new(EveryBar));
    let commands = instance.on_closed_bar(&bar("100", "105"), &region, true, true);
    assert_eq!(
        commands,
        vec![Command::PlaceMarket {
            side: Side::Buy,
            quantity: Decimal::ONE,
            bracket: Bracket::whole(Some(dec("104")), Some(dec("106"))),
        }]
    );
    assert!(instance.status_line().starts_with("fired"));
}

/// The other half of the port's new method: a ruler with no honest
/// provisional reading keeps the default and is simply never previewed.
///
/// The fake below fires on *every* closed bar and declines to preview,
/// which is exactly the pair that would expose a consumer guessing. An
/// alarm that fell back to the closed-bar path for a trigger saying "I
/// cannot judge a bar that has not finished" would announce a signal
/// that ruler never made.
#[test]
fn a_trigger_that_declines_to_preview_is_never_previewed() {
    struct EveryClosedBar;
    impl Trigger for EveryClosedBar {
        fn on_closed_bar(&mut self, cx: &TriggerContext<'_>) -> Option<Signal> {
            Some(Signal {
                side: Side::Buy,
                reference: cx.bar.close,
                projection: Decimal::ONE,
                entry: Default::default(),
            })
        }
        fn status(&self) -> String {
            "always".to_owned()
        }
        fn refusal(&self) -> Option<&'static str> {
            // Fires on every bar, so it never declines one.
            None
        }
    }
    let region = Region::new(dec("100"), dec("110"));
    let mut instance = ArmedStrategy::new(params(Side::Buy), Box::new(EveryClosedBar));
    let forming = bar("100", "105");
    assert_eq!(
        instance.preview_opportunity(&forming, &region, true),
        None,
        "the default preview says nothing, and nothing is what the caller hears"
    );
    // The same bar, closed, is a signal — so the silence above is the
    // port's default speaking, not the fixture failing to qualify.
    assert!(
        !instance
            .on_closed_bar(&forming, &region, true, true)
            .is_empty()
    );
    assert_eq!(instance.last_close_opportunity(), Some(Opportunity::Market));
}

/// The history a trigger reads: closed bars only, oldest first, never
/// the judged bar, bounded by `history_bars`, and gone after a reset.
#[test]
fn a_trigger_reads_bounded_closed_history() {
    use std::cell::RefCell;
    use std::rc::Rc;

    type Seen = Rc<RefCell<Vec<(Decimal, Vec<Decimal>)>>>;
    struct Recorder(Seen);
    impl Recorder {
        fn note(&self, cx: &TriggerContext<'_>) {
            let history = cx.history.iter().map(|bar| bar.close).collect();
            self.0.borrow_mut().push((cx.bar.close, history));
        }
    }
    impl Trigger for Recorder {
        fn on_closed_bar(&mut self, cx: &TriggerContext<'_>) -> Option<Signal> {
            self.note(cx);
            None
        }
        fn preview(&self, cx: &TriggerContext<'_>) -> Option<Signal> {
            self.note(cx);
            None
        }
        fn history_bars(&self) -> usize {
            2
        }
        fn status(&self) -> String {
            "recording".to_owned()
        }
        fn refusal(&self) -> Option<&'static str> {
            Some("recorder never fires")
        }
    }

    let seen = Seen::default();
    let region = Region::new(dec("100"), dec("110"));
    let mut instance = ArmedStrategy::new(params(Side::Buy), Box::new(Recorder(Rc::clone(&seen))));
    assert_eq!(
        instance.trigger().warmup_bars(),
        2,
        "warmup covers history by default"
    );
    instance.warm(&[bar("100", "101")]);
    instance.on_closed_bar(&bar("101", "102"), &region, true, true);
    instance.on_closed_bar(&bar("102", "103"), &region, true, true);
    let _ = instance.preview_opportunity(&bar("103", "109"), &region, true);
    instance.on_closed_bar(&bar("103", "104"), &region, true, true);
    let _ = instance.disarm(DisarmReason::BarSpecChanged);
    instance.rearm();
    instance.on_closed_bar(&bar("104", "105"), &region, true, true);

    let expected: Vec<(Decimal, Vec<Decimal>)> = vec![
        (dec("101"), vec![]),
        (dec("102"), vec![dec("101")]),
        (dec("103"), vec![dec("101"), dec("102")]),
        // The forming bar reads the same history and joins none of it.
        (dec("109"), vec![dec("102"), dec("103")]),
        (dec("104"), vec![dec("102"), dec("103")]),
        // A series reset forgets the bars of the series that ended.
        (dec("105"), vec![]),
    ];
    assert_eq!(*seen.borrow(), expected);
}

/// "Never fire unprotected" extends past the fill: a bracket the
/// simulator dropped at fill time closes the operation at the next
/// print and disarms by name.
#[test]
fn a_dropped_bracket_closes_the_position_and_disarms_by_name() {
    let region = Region::new(dec("100"), dec("110"));
    let mut instance = force_instance(Side::Buy);
    warm_then_force(&mut instance, &region);
    let order = quantick_trading::Order {
        id: OrderId(7),
        side: Side::Buy,
        kind: quantick_trading::EntryKind::Market,
        price: None,
        quantity: Decimal::ONE,
        bracket: Bracket::none(),
        cancel_at: None,
        flat_only: false,
        placed_ms: 0,
        role: quantick_trading::OrderRole::Entry,
        oco: None,
        reduce_only: false,
        origin: None,
    };
    let _ = instance.on_sim_events(&[VenueEvent::Placed(order)]);

    // The fill and the drop arrive in one batch, exactly as the
    // simulator reports them when the market outran the level.
    let fill = quantick_trading::Fill {
        timestamp_ms: 1,
        agg_id: 10,
        side: Side::Buy,
        price: dec("102.9"),
        quantity: Decimal::ONE,
        role: quantick_trading::FillRole::Entry(OrderId(7)),
    };
    let commands = instance.on_sim_events(&[
        VenueEvent::Filled(fill),
        VenueEvent::BracketDropped {
            reason: RejectReason::StopLossOnWrongSide(Side::Buy),
        },
    ]);
    assert_eq!(commands, vec![Command::ClosePosition]);
    assert_eq!(
        instance.state(),
        &ArmedState::Disarmed {
            reason: DisarmReason::ProtectionDropped
        }
    );

    // A drop in some *later* batch (a manual SetBracket the human
    // fumbled) is not this instance's to act on: no fill of ours
    // arrived with it.
    let mut bystander = force_instance(Side::Buy);
    warm_then_force(&mut bystander, &region);
    let _ = bystander.on_sim_events(&[VenueEvent::Placed(quantick_trading::Order {
        id: OrderId(9),
        side: Side::Buy,
        kind: quantick_trading::EntryKind::Market,
        price: None,
        quantity: Decimal::ONE,
        bracket: Bracket::none(),
        cancel_at: None,
        flat_only: false,
        placed_ms: 0,
        role: quantick_trading::OrderRole::Entry,
        oco: None,
        reduce_only: false,
        origin: None,
    })]);
    let commands = bystander.on_sim_events(&[VenueEvent::BracketDropped {
        reason: RejectReason::TakeProfitOnWrongSide(Side::Buy),
    }]);
    assert!(commands.is_empty());
    assert!(matches!(bystander.state(), ArmedState::Fired { .. }));
}

/// Re-arming after the *series itself* changed resets the ruler — an
/// average blending two tapes judges with a ruler no chart shows — but
/// re-arming after a completed shot keeps the warm window.
#[test]
fn rearm_resets_the_ruler_only_when_the_series_changed_under_it() {
    let region = Region::new(dec("100"), dec("110"));

    // Series changed: the window restarts and the badge says warmup.
    let mut instance = force_instance(Side::Buy);
    instance.on_closed_bar(&bar("100", "101"), &region, true, true);
    instance.on_closed_bar(&bar("101", "102"), &region, true, true);
    let _ = instance.disarm(DisarmReason::BarSpecChanged);
    instance.rearm();
    assert_eq!(instance.state(), &ArmedState::Armed);
    assert_eq!(instance.trigger().status(), "waiting for bars 0/3");

    // Same series, one-shot done: the window survives and the very
    // next force bar fires without a fresh warmup.
    let mut instance = force_instance(Side::Buy);
    warm_then_force(&mut instance, &region);
    let _ = instance.disarm(DisarmReason::User);
    instance.rearm();
    let commands = instance.on_closed_bar(&bar("102", "107.6"), &region, true, true);
    assert_eq!(
        commands.len(),
        1,
        "a user disarm keeps the warm window: {commands:?}"
    );
}

// ---- the break/retest policy ----

fn retest_instance(side: Side) -> ArmedStrategy {
    ArmedStrategy::new(
        StrategyParams {
            on_break: BreakPolicy::RetestLimit,
            ..params(side)
        },
        Box::new(ForceTrigger::new(ForceParams {
            window: 3,
            min_factor: dec("1.5"),
            max_factor: dec("2.5"),
            min_range: Decimal::ZERO,
        })),
    )
}

/// Warm the window, then close a body-4 sell force bar at 104, cutting
/// below the 105–115 region. Range 6 (high 109, low 103): the bracket
/// anchored on the bar is SL 110 / TP 98.
fn warm_then_sell_cut(instance: &mut ArmedStrategy, region: &Region) -> Vec<Command> {
    assert!(
        instance
            .on_closed_bar(&bar("110", "109"), region, true, true)
            .is_empty()
    );
    assert!(
        instance
            .on_closed_bar(&bar("109", "108"), region, true, true)
            .is_empty()
    );
    instance.on_closed_bar(&bar("108", "104"), region, true, true)
}

#[test]
fn a_sell_cut_below_the_region_rests_a_retest_limit_at_the_cut_edge() {
    let region = Region::new(dec("105"), dec("115"));
    let mut instance = retest_instance(Side::Sell);
    let commands = warm_then_sell_cut(&mut instance, &region);
    assert_eq!(
        commands,
        vec![Command::PlaceLimit {
            side: Side::Sell,
            quantity: Decimal::ONE,
            price: dec("105"),
            bracket: Bracket::whole(Some(dec("110")), Some(dec("98"))),
            cancel_at: Some(dec("98")),
            flat_only: true,
        }],
        "the limit rests at the cut edge, bracketed off the trigger bar, \
         expiring at the bar's own target"
    );
    assert_eq!(
        instance.state(),
        &ArmedState::Fired {
            order_id: None,
            retest: true
        }
    );
    assert!(instance.status_line().starts_with("retest limit resting"));
}

#[test]
fn a_buy_cut_above_the_region_mirrors_the_retest() {
    let region = Region::new(dec("90"), dec("100"));
    let mut instance = retest_instance(Side::Buy);
    instance.on_closed_bar(&bar("95", "96"), &region, true, true);
    instance.on_closed_bar(&bar("96", "97"), &region, true, true);
    let commands = instance.on_closed_bar(&bar("97", "101"), &region, true, true);
    // Close 101, range 6 (high 102, low 96): TP 107, SL 95, edge 100.
    assert_eq!(
        commands,
        vec![Command::PlaceLimit {
            side: Side::Buy,
            quantity: Decimal::ONE,
            price: dec("100"),
            bracket: Bracket::whole(Some(dec("95")), Some(dec("107"))),
            cancel_at: Some(dec("107")),
            flat_only: true,
        }]
    );
}

/// Default off: the cut holds fire exactly as before the option
/// existed, and the badge names the gate instead of staying mute.
#[test]
fn the_default_policy_ignores_the_cut_and_names_the_gate() {
    let region = Region::new(dec("105"), dec("115"));
    let mut instance = ArmedStrategy::new(
        params(Side::Sell),
        Box::new(ForceTrigger::new(ForceParams {
            window: 3,
            min_factor: dec("1.5"),
            max_factor: dec("2.5"),
            min_range: Decimal::ZERO,
        })),
    );
    assert!(warm_then_sell_cut(&mut instance, &region).is_empty());
    assert_eq!(instance.state(), &ArmedState::Armed);
    assert_eq!(
        instance.status_line(),
        "armed · trigger held: cut the region, retest option off",
        "the bar did its part; the option is what held fire, and the \
         badge blames the option rather than the bar"
    );
}

/// A close beyond the *opposite* edge is a miss, never a retest: a sell
/// bar closing above the region has not cut anything downward. Its note
/// is pinned here so it cannot silently become the same sentence a real
/// cut produces — the two mean opposite things to a trader.
///
/// Like the market-path test above, this holds on both sides of the
/// fix: it guards against over-correction and against the note drifting,
/// not against the reported bug.
#[test]
fn a_cut_beyond_the_opposite_edge_never_arms_a_retest() {
    let region = Region::new(dec("90"), dec("100"));
    let mut instance = retest_instance(Side::Sell);
    instance.on_closed_bar(&bar("110", "109"), &region, true, true);
    instance.on_closed_bar(&bar("109", "108"), &region, true, true);
    // A body-4 sell force bar closing at 104 — above the whole region.
    let commands = instance.on_closed_bar(&bar("108", "104"), &region, true, true);
    assert!(commands.is_empty());
    assert_eq!(instance.state(), &ArmedState::Armed);
    assert_eq!(
        instance.status_line(),
        "armed · trigger held: closed outside region"
    );
}

/// The geometry outranks the projection. A crash bar whose body never
/// came near the region also prices an impossible take profit; before
/// the gates were reordered the badge blamed the projection, sending
/// the trader to tune multipliers that were never the reason this bar
/// did not trade.
#[test]
fn a_bar_that_cut_nothing_blames_the_geometry_not_the_projection() {
    // Region far above the tape: nothing here could ever have traded.
    let region = Region::new(dec("300"), dec("320"));
    let mut instance = retest_instance(Side::Sell);
    instance.on_closed_bar(&bar("102", "101"), &region, true, true);
    instance.on_closed_bar(&bar("101", "100"), &region, true, true);
    // Close 90 with range 110 prices the take profit at -20: invalid.
    let commands = instance.on_closed_bar(&wicked("100", "96", "200", "90"), &region, true, true);
    assert!(commands.is_empty());
    assert_eq!(
        instance.status_line(),
        "armed · trigger held: the body never cut the region",
        "the bar's geometry is the honest reason, not a leg it would never have used"
    );
}

/// The reported bug, in the shape that proves it. A sell region sits at
/// 105–115 and the force bar's *shadow* reaches 106, right into the
/// band — but its body opened at 100 and closed at 96, entirely below
/// the region, so it cut nothing. The old close-only rule rested a
/// limit at 105: an order inside a band the bar's body never entered,
/// which is what the trader saw on the chart.
///
/// The numbers are chosen so the pre-fix code really did place that
/// order — range 10 puts SL at 106 and TP at 86, both clear of the 105
/// edge — otherwise this test would pass against the bug it names.
#[test]
fn a_body_below_the_region_rests_nothing_however_far_its_wick_reaches() {
    let region = Region::new(dec("105"), dec("115"));
    let mut instance = retest_instance(Side::Sell);
    instance.on_closed_bar(&bar("102", "101"), &region, true, true);
    instance.on_closed_bar(&bar("101", "100"), &region, true, true);
    // Body 4 over average (1+1+4)/3 = 2: a genuine force bar.
    let commands = instance.on_closed_bar(&wicked("100", "96", "106", "96"), &region, true, true);
    assert!(
        commands.is_empty(),
        "a body that never crossed the edge rests no limit: {commands:?}"
    );
    assert_eq!(instance.state(), &ArmedState::Armed);
    assert_eq!(
        instance.status_line(),
        "armed · trigger held: the body never cut the region"
    );
}

/// The buy mirror, built the same way: the shadow dips to 99 inside the
/// 90–100 band while the body runs 101 → 105 above it. Range 6 puts SL
/// at 99 and TP at 111 around the 100 edge, so the pre-fix code rested
/// a buy limit at 100 here.
#[test]
fn a_body_above_the_region_rests_nothing_however_far_its_wick_reaches() {
    let region = Region::new(dec("90"), dec("100"));
    let mut instance = retest_instance(Side::Buy);
    instance.on_closed_bar(&bar("101", "102"), &region, true, true);
    instance.on_closed_bar(&bar("102", "103"), &region, true, true);
    let commands = instance.on_closed_bar(&wicked("101", "105", "105", "99"), &region, true, true);
    assert!(
        commands.is_empty(),
        "a body that never crossed the edge rests no limit: {commands:?}"
    );
    assert_eq!(
        instance.status_line(),
        "armed · trigger held: the body never cut the region"
    );
}

/// The open is read for the *cut*, never for the market entry: a bar
/// that opened clear above a sell region and closed inside it sells at
/// market, because where it opened does not matter once it finished in
/// the band.
///
/// This one passes against the old rule too, deliberately — it does not
/// guard the reported bug, it guards the *over-correction*: a fix that
/// started demanding something of the open on the market path would
/// turn this green test red, which is the point of keeping it.
#[test]
fn an_open_outside_the_region_never_blocks_a_close_inside_it() {
    let region = Region::new(dec("100"), dec("110"));
    let mut instance = retest_instance(Side::Sell);
    instance.on_closed_bar(&bar("120", "119"), &region, true, true);
    instance.on_closed_bar(&bar("119", "118"), &region, true, true);
    // Body 4, ratio 2: opens at 112 above the 110 edge, closes at 108
    // inside the band.
    let commands = instance.on_closed_bar(&bar("112", "108"), &region, true, true);
    assert!(
        matches!(commands.as_slice(), [Command::PlaceMarket { .. }]),
        "a close inside fires at market whatever the open did: {commands:?}"
    );
}

/// The option only changes what a *cut* does: a close inside the region
/// still fires the market entry.
#[test]
fn inside_the_region_still_fires_at_market_with_retest_on() {
    let region = Region::new(dec("100"), dec("110"));
    let mut instance = retest_instance(Side::Buy);
    let commands = warm_then_force(&mut instance, &region);
    assert!(
        matches!(commands.as_slice(), [Command::PlaceMarket { .. }]),
        "a close inside the region is the market path: {commands:?}"
    );
}

fn retest_order(id: u64) -> quantick_trading::Order {
    quantick_trading::Order {
        id: OrderId(id),
        side: Side::Sell,
        kind: quantick_trading::EntryKind::Limit,
        price: Some(dec("105")),
        quantity: Decimal::ONE,
        bracket: Bracket::whole(Some(dec("110")), Some(dec("98"))),
        cancel_at: Some(dec("98")),
        flat_only: true,
        placed_ms: 0,
        role: quantick_trading::OrderRole::Entry,
        oco: None,
        reduce_only: false,
        origin: None,
    }
}

/// The tape reaching the target first cancels the order by price: no
/// trade happened, so one-shot stops with the reason named and auto
/// goes straight back to hunting.
#[test]
fn the_target_cancel_walks_by_rearm_policy() {
    let region = Region::new(dec("105"), dec("115"));

    let mut one_shot = retest_instance(Side::Sell);
    warm_then_sell_cut(&mut one_shot, &region);
    let order = retest_order(4);
    let _ = one_shot.on_sim_events(&[VenueEvent::Placed(order.clone())]);
    let _ = one_shot.on_sim_events(&[VenueEvent::Cancelled {
        order,
        reason: quantick_trading::CancelReason::PriceTouched,
    }]);
    assert_eq!(
        one_shot.state(),
        &ArmedState::Disarmed {
            reason: DisarmReason::TargetBeforeRetest
        }
    );
    assert_eq!(one_shot.status_line(), "target hit before retest");

    let mut auto = ArmedStrategy::new(
        StrategyParams {
            rearm: Rearm::Auto,
            on_break: BreakPolicy::RetestLimit,
            ..params(Side::Sell)
        },
        Box::new(ForceTrigger::new(ForceParams {
            window: 3,
            min_factor: dec("1.5"),
            max_factor: dec("2.5"),
            min_range: Decimal::ZERO,
        })),
    );
    warm_then_sell_cut(&mut auto, &region);
    let order = retest_order(5);
    let _ = auto.on_sim_events(&[VenueEvent::Placed(order.clone())]);
    let _ = auto.on_sim_events(&[VenueEvent::Cancelled {
        order,
        reason: quantick_trading::CancelReason::PriceTouched,
    }]);
    assert_eq!(
        auto.state(),
        &ArmedState::Armed,
        "auto re-arms and keeps hunting after the target kills the order"
    );
}

/// The stand-down (the simulator declined the fill because a human's
/// position occupied the account) walks like the target cancel: named
/// stop for one-shot, straight back to hunting for auto.
#[test]
fn the_stand_down_walks_by_rearm_policy() {
    let region = Region::new(dec("105"), dec("115"));

    let mut one_shot = retest_instance(Side::Sell);
    warm_then_sell_cut(&mut one_shot, &region);
    let order = retest_order(14);
    let _ = one_shot.on_sim_events(&[VenueEvent::Placed(order.clone())]);
    let _ = one_shot.on_sim_events(&[VenueEvent::Cancelled {
        order,
        reason: quantick_trading::CancelReason::AccountOccupied,
    }]);
    assert_eq!(
        one_shot.state(),
        &ArmedState::Disarmed {
            reason: DisarmReason::AccountOccupied
        }
    );
    assert_eq!(one_shot.status_line(), "stood down — account busy");

    let mut auto = ArmedStrategy::new(
        StrategyParams {
            rearm: Rearm::Auto,
            on_break: BreakPolicy::RetestLimit,
            ..params(Side::Sell)
        },
        Box::new(ForceTrigger::new(ForceParams {
            window: 3,
            min_factor: dec("1.5"),
            max_factor: dec("2.5"),
            min_range: Decimal::ZERO,
        })),
    );
    warm_then_sell_cut(&mut auto, &region);
    let order = retest_order(15);
    let _ = auto.on_sim_events(&[VenueEvent::Placed(order.clone())]);
    let _ = auto.on_sim_events(&[VenueEvent::Cancelled {
        order,
        reason: quantick_trading::CancelReason::AccountOccupied,
    }]);
    assert_eq!(auto.state(), &ArmedState::Armed);
}

/// A human sweep (flatten / cancel-all) of the resting retest limit is
/// still the old story: the bot does not insist.
#[test]
fn a_swept_retest_limit_disarms_as_entry_cancelled() {
    let region = Region::new(dec("105"), dec("115"));
    let mut instance = retest_instance(Side::Sell);
    warm_then_sell_cut(&mut instance, &region);
    let order = retest_order(6);
    let _ = instance.on_sim_events(&[VenueEvent::Placed(order.clone())]);
    let _ = instance.on_sim_events(&[VenueEvent::Cancelled {
        order,
        reason: quantick_trading::CancelReason::Flatten,
    }]);
    assert_eq!(
        instance.state(),
        &ArmedState::Disarmed {
            reason: DisarmReason::EntryCancelled
        }
    );
}

#[test]
fn the_retest_fill_walks_to_in_position() {
    let region = Region::new(dec("105"), dec("115"));
    let mut instance = retest_instance(Side::Sell);
    warm_then_sell_cut(&mut instance, &region);
    let _ = instance.on_sim_events(&[VenueEvent::Placed(retest_order(7))]);
    let fill = quantick_trading::Fill {
        timestamp_ms: 9,
        agg_id: 30,
        side: Side::Sell,
        price: dec("105"),
        quantity: Decimal::ONE,
        role: quantick_trading::FillRole::Entry(OrderId(7)),
    };
    let _ = instance.on_sim_events(&[VenueEvent::Filled(fill)]);
    assert_eq!(instance.state(), &ArmedState::InPosition);
}

/// Disarming over a resting entry sweeps it: the returned commands
/// cancel the order the bot placed — except under a timeline reset,
/// where the simulator's own reset already cancels everything with the
/// honest reason.
#[test]
fn disarm_sweeps_the_pending_retest_limit() {
    let region = Region::new(dec("105"), dec("115"));
    let mut instance = retest_instance(Side::Sell);
    warm_then_sell_cut(&mut instance, &region);
    let _ = instance.on_sim_events(&[VenueEvent::Placed(retest_order(8))]);
    let commands = instance.disarm(DisarmReason::User);
    assert_eq!(commands, vec![Command::CancelOrder { id: OrderId(8) }]);

    let mut instance = retest_instance(Side::Sell);
    warm_then_sell_cut(&mut instance, &region);
    let _ = instance.on_sim_events(&[VenueEvent::Placed(retest_order(9))]);
    let commands = instance.disarm(DisarmReason::TimelineReset);
    assert!(
        commands.is_empty(),
        "the simulator's reset owns that cancellation"
    );
}

/// The account gate, restored after a branch that removed it: an
/// instance holds while the account carries a position, and the badge
/// names that gate like any other.
///
/// It reads as a cross-region coupling and the trader asked for it
/// gone. It cannot go while `quantick-sim` models **one** netted
/// position with **one** exit ladder: a bracketed second entry on the
/// same side replaces that ladder wholesale (`simulator.rs`), so the
/// first instance keeps a badge reading "in position" over a position
/// whose stop it no longer owns. Removing
/// this gate is a simulator change — per-region accounts — not a
/// kernel one.
#[test]
fn a_busy_account_holds_the_order_and_still_reports_the_opportunity() {
    let region = Region::new(dec("100"), dec("110"));
    let mut instance = force_instance(Side::Buy);
    instance.on_closed_bar(&bar("100", "101"), &region, true, false);
    instance.on_closed_bar(&bar("101", "102"), &region, true, false);
    let commands = instance.on_closed_bar(&bar("102", "106"), &region, true, false);

    assert!(commands.is_empty(), "a busy account places nothing");
    assert_eq!(
        instance.status_line(),
        "armed · trigger held: account not flat"
    );
    assert_eq!(
        instance.hold_reason(),
        Some(HoldReason {
            reason: "account not flat",
            fresh: true,
        })
    );
    assert_eq!(
        instance.last_close_opportunity(),
        Some(Opportunity::Market),
        "the setup happened, whoever was holding the account"
    );
}

/// A refusal is a statement about a bar, and it stops being one when
/// the next bar closes. A surface that prints it flat says "the bot is
/// blocked" about an account that may have gone flat twenty bars ago —
/// the same misinformation as the silence this exists to end, pointing
/// the other way. So the reason travels with its tense.
#[test]
fn a_refusal_says_whether_it_is_about_the_bar_that_just_closed() {
    // Wide enough that the bar which finally fires still closes inside
    // it: the point here is the tense of the reason, not the geometry.
    let region = Region::new(dec("100"), dec("115"));
    let mut instance = force_instance(Side::Buy);
    assert_eq!(instance.hold_reason(), None, "nothing refused yet");

    // A busy account holds this bar's force bar.
    instance.on_closed_bar(&bar("100", "101"), &region, true, false);
    instance.on_closed_bar(&bar("101", "102"), &region, true, false);
    instance.on_closed_bar(&bar("102", "106"), &region, true, false);
    assert_eq!(
        instance.hold_reason(),
        Some(HoldReason {
            reason: "account not flat",
            fresh: true,
        }),
        "about the bar that just closed"
    );

    // The next bar carries no signal: the refusal stands, and says so.
    instance.on_closed_bar(&bar("106", "107"), &region, true, true);
    assert_eq!(
        instance.hold_reason(),
        Some(HoldReason {
            reason: "account not flat",
            fresh: false,
        }),
        "still readable, no longer a claim about now"
    );
    assert!(
        instance
            .status_line()
            .ends_with("· last held: account not flat"),
        "and the sentence carries the tense too: {}",
        instance.status_line()
    );

    // Something happening clears it: the order goes out.
    let commands = instance.on_closed_bar(&bar("107", "113"), &region, true, true);
    assert!(
        matches!(commands.as_slice(), [Command::PlaceMarket { .. }]),
        "the setup fired: {commands:?}"
    );
    assert_eq!(
        instance.hold_reason(),
        None,
        "a refusal is cleared by something happening, never by nothing"
    );
}

/// A projected leg that does not clear the entry edge would be dropped
/// at fill time — so it holds fire instead, and says why.
#[test]
fn a_bracket_leg_that_does_not_clear_the_edge_holds_fire() {
    let region = Region::new(dec("105"), dec("115"));
    let mut instance = ArmedStrategy::new(
        StrategyParams {
            sl_mult: dec("0.1"),
            on_break: BreakPolicy::RetestLimit,
            ..params(Side::Sell)
        },
        Box::new(ForceTrigger::new(ForceParams {
            window: 3,
            min_factor: dec("1.5"),
            max_factor: dec("2.5"),
            min_range: Decimal::ZERO,
        })),
    );
    // SL = 104 + 0.1 × 6 = 104.6, below the 105 edge a short entered
    // there needs it above.
    assert!(warm_then_sell_cut(&mut instance, &region).is_empty());
    assert_eq!(instance.state(), &ArmedState::Armed);
    assert_eq!(
        instance.status_line(),
        "armed · trigger held: the retest bracket does not clear the edge"
    );
}

/// Every gate that holds a seen trigger names itself, and the note
/// clears on the next signal-less bar so the ruler narrates again.
#[test]
fn held_triggers_name_their_gate_on_the_badge() {
    let region = Region::new(dec("100"), dec("110"));

    // Opposite side: a buy force bar for a sell instance.
    let mut instance = force_instance(Side::Sell);
    warm_then_force(&mut instance, &region);
    assert_eq!(
        instance.status_line(),
        "armed · trigger held: opposite side"
    );

    // Region not active on this bar.
    let mut instance = force_instance(Side::Buy);
    instance.on_closed_bar(&bar("100", "101"), &region, true, true);
    instance.on_closed_bar(&bar("101", "102"), &region, true, true);
    instance.on_closed_bar(&bar("102", "106"), &region, false, true);
    assert_eq!(
        instance.status_line(),
        "armed · trigger held: region not active on this bar"
    );

    // The next quiet bar hands the badge back to the ruler — and keeps
    // the refusal behind it. A trader reads this badge after the move,
    // and a single quiet bar used to erase the only sentence explaining
    // why the setup they watched go by was declined.
    instance.on_closed_bar(&bar("106", "107"), &region, true, true);
    let line = instance.status_line();
    assert!(
        line.starts_with("armed · quiet"),
        "the ruler speaks again: {line}"
    );
    assert!(
        line.ends_with("· last held: region not active on this bar"),
        "and the refusal is still readable: {line}"
    );

    // Something *happening* is what clears it: an order going out.
    let mut instance = force_instance(Side::Buy);
    warm_then_force(&mut instance, &region);
    assert!(
        !instance.status_line().contains("last held"),
        "a fired instance carries no standing refusal: {}",
        instance.status_line()
    );
}

/// The force ruler declares its own warmup depth, so a consumer can
/// re-warm it from the series after a reset instead of hardcoding 20.
#[test]
fn the_force_trigger_declares_its_warmup_depth() {
    let instance = force_instance(Side::Buy);
    assert_eq!(instance.trigger().warmup_bars(), 3);
}

fn alarm_only_instance(side: Side) -> ArmedStrategy {
    ArmedStrategy::new(
        StrategyParams {
            execution: Execution::AlarmOnly,
            ..params(side)
        },
        Box::new(ForceTrigger::new(ForceParams {
            window: 3,
            min_factor: dec("1.5"),
            max_factor: dec("2.5"),
            min_range: Decimal::ZERO,
        })),
    )
}

/// A spent one-shot instance has stopped trading, not stopped watching.
/// Its ruler keeps running (the port's contract) and so does the
/// opportunity it reports — which is what keeps the alarm speaking
/// after the single operation the trader allowed it has closed.
#[test]
fn a_finished_one_shot_still_reports_the_opportunities_it_will_not_take() {
    let region = Region::new(dec("100"), dec("110"));
    let mut instance = force_instance(Side::Buy);
    assert!(!warm_then_force(&mut instance, &region).is_empty());
    let order = quantick_trading::Order {
        id: OrderId(7),
        side: Side::Buy,
        kind: quantick_trading::EntryKind::Market,
        price: None,
        quantity: Decimal::ONE,
        bracket: Bracket::none(),
        cancel_at: None,
        flat_only: false,
        placed_ms: 0,
        role: quantick_trading::OrderRole::Entry,
        oco: None,
        reduce_only: false,
        origin: None,
    };
    let _ = instance.on_sim_events(&[VenueEvent::Placed(order)]);
    let _ = instance.on_sim_events(&[VenueEvent::Filled(quantick_trading::Fill {
        timestamp_ms: 1,
        agg_id: 10,
        side: Side::Buy,
        price: dec("106"),
        quantity: Decimal::ONE,
        role: quantick_trading::FillRole::Entry(OrderId(7)),
    })]);
    // Flat again on the next bar: the one shot is spent.
    instance.on_closed_bar(&bar("106", "107"), &region, true, true);
    assert_eq!(instance.state(), &ArmedState::Done);

    // Another force bar closing inside the region, with nothing left to
    // trade it: bodies 1, 1, then 4 — ratio 2, the same force.
    instance.on_closed_bar(&bar("107", "108"), &region, true, true);
    let commands = instance.on_closed_bar(&bar("104", "108"), &region, true, true);
    assert!(commands.is_empty(), "a finished one shot places nothing");
    assert_eq!(
        instance.last_close_opportunity(),
        Some(Opportunity::Market),
        "a spent instance still recognises the setup it will not trade"
    );
}

/// [`Execution::AlarmOnly`]: the instance judges the bar exactly as a
/// trading one does, reports the opportunity, emits nothing, and — the
/// part that matters — stays armed. An instance that spent itself on an
/// order it never placed would go quiet on the very next setup.
#[test]
fn an_alarm_only_instance_places_nothing_and_keeps_watching() {
    let region = Region::new(dec("100"), dec("110"));
    let mut instance = alarm_only_instance(Side::Buy);
    let commands = warm_then_force(&mut instance, &region);
    assert!(commands.is_empty(), "alarm only places nothing");
    assert_eq!(instance.state(), &ArmedState::Armed);
    assert_eq!(
        instance.status_line(),
        "armed · alarm only — no order placed"
    );
    assert_eq!(instance.last_close_opportunity(), Some(Opportunity::Market));

    // And again on the next setup: nothing was spent. Two body-1 bars
    // walk the window back to [1, 1] before the body-4 force bar.
    instance.on_closed_bar(&bar("106", "107"), &region, true, true);
    instance.on_closed_bar(&bar("107", "108"), &region, true, true);
    let commands = instance.on_closed_bar(&bar("104", "108"), &region, true, true);
    assert!(commands.is_empty());
    assert_eq!(instance.state(), &ArmedState::Armed);
    assert_eq!(instance.last_close_opportunity(), Some(Opportunity::Market));
}

/// An alarm-only instance is not a blind one: a bar that never reached
/// the region is refused by the geometry and named by it, so a trader
/// tuning a silent alarm is told what actually held it.
#[test]
fn an_alarm_only_instance_still_names_the_geometry_that_held_it() {
    let region = Region::new(dec("100"), dec("110"));
    let mut instance = alarm_only_instance(Side::Buy);
    instance.on_closed_bar(&bar("120", "121"), &region, true, true);
    instance.on_closed_bar(&bar("121", "122"), &region, true, true);
    instance.on_closed_bar(&bar("122", "126"), &region, true, true);
    assert_eq!(
        instance.status_line(),
        "armed · trigger held: the body never cut the region"
    );
    assert_eq!(instance.last_close_opportunity(), None);
}

/// The line the mid-bar alarm must never cross: reading the forming bar
/// is `&self`, so it cannot place an order, cannot move the state
/// machine, and cannot advance the ruler. The proof is that the *same*
/// bar, previewed any number of times and then closed, walks exactly
/// the path it would have walked with no preview at all.
#[test]
fn previewing_the_forming_bar_emits_no_command_and_moves_nothing() {
    let region = Region::new(dec("100"), dec("110"));
    let mut previewed = force_instance(Side::Buy);
    let mut untouched = force_instance(Side::Buy);
    for warm in [bar("100", "101"), bar("101", "102")] {
        previewed.on_closed_bar(&warm, &region, true, true);
        untouched.on_closed_bar(&warm, &region, true, true);
    }

    // The bar forming toward the force close, judged over and over.
    let forming = bar("102", "106");
    for _ in 0..50 {
        assert_eq!(
            previewed.preview_opportunity(&forming, &region, true),
            Some(Opportunity::Market),
            "the forming bar already qualifies"
        );
    }
    assert_eq!(previewed.state(), &ArmedState::Armed);
    assert_eq!(
        previewed.status_line(),
        untouched.status_line(),
        "a preview leaves the ruler's own narration alone"
    );

    // Now close it. Both instances must answer identically: fifty
    // previews changed nothing at all.
    let previewed_commands = previewed.on_closed_bar(&forming, &region, true, true);
    let untouched_commands = untouched.on_closed_bar(&forming, &region, true, true);
    assert_eq!(previewed_commands, untouched_commands);
    assert_eq!(
        previewed_commands.len(),
        1,
        "the closed bar is the one that fires"
    );
    assert_eq!(previewed.state(), untouched.state());
    assert_eq!(previewed.status_line(), untouched.status_line());
}

/// The preview reads the same gates the order does, so it holds on the
/// same bars: the wrong side, a dead region, a body that never reached
/// the band. A preview that were more permissive would alarm the trader
/// into a trade this strategy would not take.
#[test]
fn the_preview_holds_on_exactly_the_bars_the_order_holds_on() {
    let region = Region::new(dec("100"), dec("110"));
    let mut sell = force_instance(Side::Sell);
    let mut buy = force_instance(Side::Buy);
    for warm in [bar("100", "101"), bar("101", "102")] {
        sell.on_closed_bar(&warm, &region, true, true);
        buy.on_closed_bar(&warm, &region, true, true);
    }
    let force = bar("102", "106");

    // A buy force bar for a sell instance: the wrong side.
    assert_eq!(sell.preview_opportunity(&force, &region, true), None);
    // The region is not active on this bar.
    assert_eq!(buy.preview_opportunity(&force, &region, false), None);
    // A quiet bar is not a signal, however active the region is.
    assert_eq!(
        buy.preview_opportunity(&bar("102", "103"), &region, true),
        None
    );
    // The qualifying case, so the test cannot pass by always saying no.
    assert_eq!(
        buy.preview_opportunity(&force, &region, true),
        Some(Opportunity::Market)
    );
}

/// A cut is an opportunity only when the policy would rest on it. The
/// preview follows [`BreakPolicy`] rather than inventing a second
/// answer, so the alarm never announces a setup the strategy ignores.
#[test]
fn the_preview_follows_the_break_policy_on_a_cutting_bar() {
    let region = Region::new(dec("105"), dec("115"));
    // Opens at 110, inside the band, and finishes at 102, below its
    // low: the body crossed the edge a sell leaves by. Body 8 against
    // two body-2 neighbours is ratio 2 — force.
    let cutting = bar("110", "102");
    let ruler = ForceParams {
        window: 3,
        min_factor: dec("1.5"),
        max_factor: dec("2.5"),
        min_range: Decimal::ZERO,
    };
    let mut ignoring = ArmedStrategy::new(
        params(Side::Sell),
        Box::new(ForceTrigger::new(ruler.clone())),
    );
    let mut resting = ArmedStrategy::new(
        StrategyParams {
            on_break: BreakPolicy::RetestLimit,
            ..params(Side::Sell)
        },
        Box::new(ForceTrigger::new(ruler)),
    );
    for warm in [bar("112", "110"), bar("110", "112")] {
        ignoring.on_closed_bar(&warm, &region, true, true);
        resting.on_closed_bar(&warm, &region, true, true);
    }

    assert_eq!(
        ignoring.preview_opportunity(&cutting, &region, true),
        None,
        "with the retest option off, a cut is not an opportunity"
    );
    assert_eq!(
        resting.preview_opportunity(&cutting, &region, true),
        Some(Opportunity::Retest { edge: dec("105") })
    );
}

/// Every way the ruler can decline a bar has a name a machine can read.
///
/// This is the half of the reported defect that a screenshot cannot
/// show. A bar the ruler refuses never reaches a gate, so `hold_reason`
/// keeps pointing at an older bar — and until `ruler_refusal` existed
/// there was no value anywhere saying *this* bar was declined by the
/// ruler, only prose in a badge. An operator that is not looking at the
/// chart had no way to answer "why did nothing happen here?".
///
/// One assertion per verdict, so a sixth one cannot be added without
/// deciding what it is called.
#[test]
fn every_ruler_verdict_that_declines_a_bar_has_a_readable_name() {
    let region = Region::new(dec("100"), dec("110"));
    let banded = |min_range: &str| {
        ArmedStrategy::new(
            params(Side::Buy),
            Box::new(ForceTrigger::new(ForceParams {
                window: 3,
                min_factor: dec("1.5"),
                max_factor: dec("2.5"),
                min_range: dec(min_range),
            })),
        )
    };

    // Nothing judged yet.
    assert_eq!(banded("0").ruler_refusal(), Some("no bars judged yet"));

    // Warmup: fewer bodies than the window.
    let mut instance = banded("0");
    instance.on_closed_bar(&bar("100", "101"), &region, true, true);
    assert_eq!(instance.ruler_refusal(), Some("ruler still warming up"));

    // Flat average: an all-doji window has no ratio to speak of.
    let mut instance = banded("0");
    for _ in 0..3 {
        instance.on_closed_bar(&bar("100", "100"), &region, true, true);
    }
    assert_eq!(instance.ruler_refusal(), Some("flat average — no ruler"));

    // No side: a warm ruler and a bar that closed where it opened.
    let mut instance = banded("0");
    for pair in [("100", "101"), ("101", "102"), ("102", "104")] {
        instance.on_closed_bar(&bar(pair.0, pair.1), &region, true, true);
    }
    instance.on_closed_bar(&bar("104", "104"), &region, true, true);
    assert_eq!(instance.ruler_refusal(), Some("doji — no side"));

    // Quiet: a body far under the band.
    let mut instance = banded("0");
    for pair in [("100", "110"), ("110", "120")] {
        instance.on_closed_bar(&bar(pair.0, pair.1), &region, true, true);
    }
    instance.on_closed_bar(&bar("120", "121"), &region, true, true);
    assert_eq!(
        instance.ruler_refusal(),
        Some("body quiet against the average")
    );

    // Exhaustion: a body far over it.
    let mut instance = banded("0");
    for pair in [("100", "110"), ("110", "120")] {
        instance.on_closed_bar(&bar(pair.0, pair.1), &region, true, true);
    }
    instance.on_closed_bar(&bar("120", "320"), &region, true, true);
    assert_eq!(instance.ruler_refusal(), Some("body above the band"));

    // Under the floor: in the band, and the candle too small in price.
    let mut instance = banded("1000");
    for pair in [("100", "110"), ("110", "120")] {
        instance.on_closed_bar(&bar(pair.0, pair.1), &region, true, true);
    }
    instance.on_closed_bar(&bar("120", "140"), &region, true, true);
    assert_eq!(instance.ruler_refusal(), Some("candle under the floor"));

    // And a bar that fires refuses nothing.
    let mut instance = banded("0");
    for pair in [("100", "110"), ("110", "120")] {
        instance.on_closed_bar(&bar(pair.0, pair.1), &region, true, true);
    }
    instance.on_closed_bar(&bar("120", "140"), &region, true, true);
    assert_eq!(
        instance.ruler_refusal(),
        None,
        "a force bar is not a refusal"
    );
}

/// The two halves answer about different bars, and that is the point.
///
/// The reported bug in one test: a gate refuses an early bar, then the
/// ruler refuses a later one. `hold_reason` still names the *gate* —
/// correctly, it is the last gate that spoke — and only `ruler_refusal`
/// is about the bar that just closed. A reader consulting one and not
/// the other gets a confident answer about the wrong candle.
#[test]
fn a_ruler_refused_bar_leaves_the_gates_reason_standing_and_says_so() {
    let region = Region::new(dec("100"), dec("110"));
    let mut instance = force_instance(Side::Buy);
    // Warm, then a force bar whose body sits entirely above the region:
    // the geometry gate refuses it by name.
    for pair in [("200", "201"), ("201", "202")] {
        instance.on_closed_bar(&bar(pair.0, pair.1), &region, true, true);
    }
    instance.on_closed_bar(&bar("202", "206"), &region, true, true);
    assert_eq!(
        instance.hold_reason().map(|held| held.reason),
        Some("the body never cut the region")
    );
    assert_eq!(instance.ruler_refusal(), None, "the ruler passed that bar");

    // Now a bar the ruler itself declines.
    instance.on_closed_bar(&bar("206", "207"), &region, true, true);
    assert_eq!(
        instance.ruler_refusal(),
        Some("body quiet against the average"),
        "this bar was refused by the ruler, and says which way"
    );
    let held = instance
        .hold_reason()
        .expect("the gate's reason still stands");
    assert_eq!(held.reason, "the body never cut the region");
    assert!(
        !held.fresh,
        "and it is marked as not being about the bar that just closed"
    );
}
