//! The tab's armed strategies, judged without a pane: drawings are plain
//! ids, their existence and regions closures.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::unreachable
)]

use crate::error::SessionError;
use quantick_engine::{Bar, Side};
use quantick_strategy::anchors::{AlarmMark, AnchoredInstance};
use quantick_strategy::presets::StoredPreset;
use quantick_strategy::runner::StrategyPort;
use quantick_strategy::sound::Cue;
use quantick_strategy::{
    ArmedStrategy, BreakPolicy, DisarmReason, Execution, ForceParams, ForceTrigger, Rearm, Region,
    StrategyParams,
};
use quantick_trading::{Bracket, Command, EntryKind, Order, OrderId, OrderRole, VenueEvent};
use rust_decimal::Decimal;

use crate::strategies::{Print, TabStrategies};

/// The window anchors to its drawing id; any copyable key will do here.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct DrawingId(pub(crate) u64);

const PANE: u64 = 7;

/// An account that records every command it is handed and is always flat.
#[derive(Default)]
pub(crate) struct RecordingPort {
    applied: Vec<Command>,
}

impl StrategyPort for RecordingPort {
    fn apply(&mut self, command: Command) -> Vec<VenueEvent> {
        self.applied.push(command);
        Vec::new()
    }

    fn is_flat(&self) -> bool {
        true
    }
}

pub(crate) fn bar(open: i64, close: i64) -> Bar {
    Bar {
        open_time: 0,
        close_time: 0,
        open: Decimal::from(open),
        high: Decimal::from(open.max(close)) + Decimal::ONE,
        low: Decimal::from(open.min(close)) - Decimal::ONE,
        close: Decimal::from(close),
        buy_volume: Decimal::ONE,
        sell_volume: Decimal::ONE,
        trade_count: 2,
    }
}

pub(crate) fn instance<D>(drawing: D) -> AnchoredInstance<D> {
    AnchoredInstance {
        drawing,
        preset: "test".to_owned(),
        spec: StoredPreset::starting_point(Side::Buy),
        armed: ArmedStrategy::new(
            StrategyParams {
                side: Side::Buy,
                quantity: Decimal::ONE,
                tp_mult: Decimal::ONE,
                sl_mult: Decimal::ONE,
                rearm: Rearm::OneShot,
                on_break: BreakPolicy::Ignore,
                execution: Execution::Paper,
                bracket: None,
            },
            Box::new(ForceTrigger::new(ForceParams {
                window: 3,
                min_factor: "1.5".parse().expect("fixture"),
                max_factor: "2.5".parse().expect("fixture"),
                min_range: Decimal::ZERO,
            })),
        ),
        alarm: None,
        cue: Cue::default(),
        mark: AlarmMark::Quiet,
    }
}

/// An instance whose 3-bar ruler fired on its third bar and whose entry,
/// order 11, is resting.
pub(crate) fn resting<D>(drawing: D) -> AnchoredInstance<D> {
    let mut riding = instance(drawing);
    let region = Region::new(Decimal::from(100), Decimal::from(110));
    let _ = riding
        .armed
        .on_closed_bar(&bar(100, 101), &region, true, true);
    let _ = riding
        .armed
        .on_closed_bar(&bar(101, 102), &region, true, true);
    let commands = riding
        .armed
        .on_closed_bar(&bar(102, 106), &region, true, true);
    assert_eq!(commands.len(), 1, "the fixture fires: {commands:?}");
    let _ = riding.armed.on_sim_events(&[VenueEvent::Placed(Order {
        id: OrderId(11),
        side: Side::Buy,
        kind: EntryKind::Market,
        price: None,
        quantity: Decimal::ONE,
        bracket: Bracket::none(),
        cancel_at: None,
        flat_only: false,
        placed_ms: 0,
        role: OrderRole::Entry,
        oco: None,
        reduce_only: false,
        origin: None,
    })]);
    riding
}

#[test]
fn orphaned_instance_returns_its_cleanup() {
    let mut strategies = TabStrategies::default();
    strategies.pane_mut(PANE).anchors.arm(resting(DrawingId(3)));
    strategies.queue_closed(PANE, &bar(106, 107), None, 4, true);
    let mut port = RecordingPort::default();
    let answer = strategies.evaluate(
        &[PANE],
        &mut port,
        Print {
            events: &[],
            now_ms: 0,
        },
        |_, _| false,
        |_, _, _| None,
        |_| None,
    );
    assert_eq!(
        port.applied,
        vec![Command::CancelOrder { id: OrderId(11) }],
        "the dead drawing's resting entry is cancelled through the port"
    );
    assert!(strategies.anchors(PANE).expect("the pane").is_empty());
    assert_eq!(answer.watching, 0);
}

#[test]
fn an_idle_pane_queues_nothing_and_a_disarm_forgets_the_queue() {
    let mut strategies: TabStrategies<DrawingId> = TabStrategies::default();
    strategies.queue_closed(PANE, &bar(1, 2), None, 0, true);
    assert!(
        strategies.pane(PANE).is_none(),
        "the per-trade path opens no entry"
    );
    let pane = strategies.pane_mut(PANE);
    pane.queue_closed(&bar(1, 2), None, 0, true);
    assert_eq!(pane.pending().len(), 0, "nothing armed, nothing cloned");
    pane.anchors.arm(instance(DrawingId(1)));
    pane.queue_closed(&bar(1, 2), None, 5, true);
    assert_eq!(pane.pending().len(), 1);
    let cleanup = pane.disarm_all(DisarmReason::TimelineReset);
    assert!(cleanup.is_empty(), "nothing was resting");
    assert!(pane.take_bars().is_empty(), "the bars of a dead series go");
}

#[test]
fn removal_and_disarm_queue_their_cancels_for_the_drain_in_pane_order() {
    let mut strategies = TabStrategies::default();
    strategies.pane_mut(9).anchors.arm(resting(DrawingId(1)));
    strategies.pane_mut(PANE).anchors.arm(resting(DrawingId(2)));
    strategies.pane_mut(9).remove_for_drawing(DrawingId(1));
    strategies.pane_mut(PANE).disarm(DrawingId(2));
    assert_eq!(
        strategies.take_cleanup(&[9, PANE]),
        vec![
            Command::CancelOrder { id: OrderId(11) },
            Command::CancelOrder { id: OrderId(11) },
        ]
    );
    assert!(
        strategies.take_cleanup(&[9, PANE]).is_empty(),
        "drained once"
    );
}

/// The drawing's Disarm reaches every bot on it still watching, and its
/// Re-arm every one that ended; another drawing's bot is left alone, and
/// an ended sibling keeps its own reason through a Disarm, so a later
/// Re-arm still re-warms the ruler a market switch emptied.
#[test]
fn disarm_and_rearm_reach_every_instance_on_the_drawing() {
    use quantick_strategy::ArmedState;

    let mut strategies = TabStrategies::default();
    let pane = strategies.pane_mut(PANE);
    pane.anchors.arm(resting(DrawingId(1)));
    pane.anchors.arm(instance(DrawingId(1)));
    pane.anchors.arm(instance(DrawingId(2)));
    pane.anchors.arm(instance(DrawingId(1)));
    let switched = pane.anchors.instances[3]
        .armed
        .disarm(DisarmReason::MarketChanged);
    assert!(switched.is_empty());
    pane.disarm(DrawingId(1));
    let watching: Vec<_> = (pane.anchors.instances.iter())
        .map(AnchoredInstance::watching)
        .collect();
    assert_eq!(
        watching,
        [false, false, true, false],
        "only drawing 1's bots stop"
    );
    assert_eq!(
        pane.anchors.instances[3].armed.state(),
        &ArmedState::Disarmed {
            reason: DisarmReason::MarketChanged
        },
        "the ended sibling keeps its reason"
    );
    assert_eq!(
        strategies.take_cleanup(&[PANE]),
        vec![Command::CancelOrder { id: OrderId(11) }]
    );

    let pane = strategies.pane_mut(PANE);
    let _ = pane.anchors.instances[2].armed.disarm(DisarmReason::User);
    let mut warmed = 0;
    pane.rearm(DrawingId(1), |_| {
        warmed += 1;
        Vec::new()
    });
    assert_eq!(warmed, 1, "only the market switch asks for a re-warm");
    let watching: Vec<_> = (pane.anchors.instances.iter())
        .map(AnchoredInstance::watching)
        .collect();
    assert_eq!(
        watching,
        [true, true, false, true],
        "drawing 1 re-armed, not 2"
    );
}

/// The replay-seek trap: a re-arm after a series reset re-warms the ruler
/// on the bars the chart already shows, so the very next force bar fires
/// instead of "re-armed" silently meaning "warming up for N more bars".
#[test]
fn a_rearm_after_a_series_reset_fires_on_the_next_force_bar() {
    let region = Region::new(Decimal::from(100), Decimal::from(110));
    for (chart, fires) in [(vec![bar(100, 101), bar(101, 102)], true), (vec![], false)] {
        let mut strategies = TabStrategies::default();
        let pane = strategies.pane_mut(PANE);
        pane.anchors.arm(instance(DrawingId(1)));
        let _ = (pane.anchors.instances[0].armed).disarm(DisarmReason::BarSpecChanged);
        pane.rearm(DrawingId(1), |_| chart.clone());
        let armed = &mut pane.anchors.instances[0].armed;
        assert_eq!(armed.state(), &quantick_strategy::ArmedState::Armed);
        // Bodies 1, 1 and then 4: ratio 2 on a full window of 3.
        let commands = armed.on_closed_bar(&bar(102, 106), &region, true, true);
        assert_eq!(
            !commands.is_empty(),
            fires,
            "warmed on {} chart bars",
            chart.len()
        );
    }
}

/// A copy of a drawing re-arms what still watches it: not a bot that
/// ended, not another drawing's, and nothing on a pane that never held one.
#[test]
fn a_copy_takes_only_the_instances_still_watching_its_source() {
    let mut strategies = TabStrategies::default();
    let pane = strategies.pane_mut(PANE);
    pane.anchors.arm(instance(DrawingId(1)));
    let mut ended = instance(DrawingId(1));
    ended.preset = "ended".to_owned();
    let _ = ended.armed.disarm(DisarmReason::User);
    pane.anchors.arm(ended);
    let mut other = instance(DrawingId(2));
    other.preset = "other".to_owned();
    pane.anchors.arm(other);
    let mut second = instance(DrawingId(1));
    second.preset = "second".to_owned();
    pane.anchors.arm(second);

    let names = |id, drawing| -> Vec<String> {
        (strategies.watching_on(id, drawing).into_iter())
            .map(|(_, name)| name)
            .collect()
    };
    assert_eq!(names(PANE, DrawingId(1)), ["test", "second"]);
    assert_eq!(names(PANE, DrawingId(2)), ["other"]);
    assert!(names(9, DrawingId(1)).is_empty(), "a pane never armed");
    assert_eq!(
        strategies.watching_on(PANE, DrawingId(1))[0].0,
        StoredPreset::starting_point(Side::Buy)
    );
}

#[test]
fn a_refused_check_arms_nothing_and_a_passed_one_warms_on_the_series() {
    let mut strategies: TabStrategies<DrawingId> = TabStrategies::default();
    let pane = strategies.pane_mut(PANE);
    let form = StoredPreset::starting_point(Side::Buy);
    let refused = pane.arm(
        DrawingId(1),
        &form,
        "BF".to_owned(),
        || Err(SessionError::region("the drawing is gone")),
        |_| unreachable!("a refused arm warms nothing"),
    );
    assert_eq!(
        refused.err().map(|error| error.to_string()).as_deref(),
        Some("the drawing is gone")
    );
    assert!(pane.anchors.is_empty());
    let mut depth = None;
    let armed = pane.arm(
        DrawingId(1),
        &form,
        "BF".to_owned(),
        || Ok(()),
        |asked| {
            depth = Some(asked);
            Vec::new()
        },
    );
    assert!(armed.is_ok(), "{armed:?}");
    assert!(depth.is_some(), "the ruler asked for its warmup");
    assert_eq!(pane.anchors.watching(), 1);
}

#[test]
fn a_sweep_walks_only_the_panes_it_is_given() {
    let mut strategies = TabStrategies::default();
    strategies.pane_mut(PANE).anchors.arm(resting(DrawingId(3)));
    strategies.queue_closed(PANE, &bar(106, 107), None, 4, true);
    let mut port = RecordingPort::default();
    let answer = strategies.evaluate(
        &[1],
        &mut port,
        Print {
            events: &[],
            now_ms: 0,
        },
        |_, _| false,
        |_, _, _| None,
        |_| None,
    );
    assert!(port.applied.is_empty());
    assert_eq!(answer.watching, 0);
    assert_eq!(strategies.pane(PANE).expect("kept").pending().len(), 1);
}
