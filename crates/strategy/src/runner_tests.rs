use super::*;
use crate::{ArmedState, DisarmReason, Execution, ForceParams, ForceTrigger, Rearm};
use crate::{BreakPolicy, Region, StrategyParams};
use quantick_engine::Side;
use quantick_trading::RejectReason;
use quantick_trading::{Bracket, EntryKind, Fill, FillRole, Order, OrderId, OrderRole};
use rust_decimal::Decimal;
use std::cell::RefCell;

/// What the fake account saw, in the order it saw it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Seen {
    Print,
    Flat,
    Apply(&'static str),
}

/// The commands these tests issue, by name.
fn named(command: &Command) -> &'static str {
    match command {
        Command::PlaceMarket {
            side: Side::Buy, ..
        } => "buy market",
        Command::ClosePosition => "close position",
        _ => "another command",
    }
}

/// An account that records every call — the flat read through a
/// shared borrow, hence the cell — and acknowledges each market entry
/// with a placement under the next order id.
#[derive(Default)]
struct RecordingPort {
    log: RefCell<Vec<Seen>>,
    next_id: u64,
}

impl RecordingPort {
    /// The account consuming a print: recorded, and its events handed
    /// back for the instances to hear.
    fn consume(&mut self, events: Vec<VenueEvent>) -> Vec<VenueEvent> {
        self.log.get_mut().push(Seen::Print);
        events
    }

    fn take_log(&mut self) -> Vec<Seen> {
        std::mem::take(self.log.get_mut())
    }
}

impl StrategyPort for RecordingPort {
    fn apply(&mut self, command: Command) -> Vec<VenueEvent> {
        self.log.get_mut().push(Seen::Apply(named(&command)));
        match command {
            Command::PlaceMarket { side, quantity, .. } => {
                self.next_id += 1;
                vec![VenueEvent::Placed(order(self.next_id, side, quantity))]
            }
            _ => Vec::new(),
        }
    }

    fn is_flat(&self) -> bool {
        self.log.borrow_mut().push(Seen::Flat);
        true
    }
}

fn order(id: u64, side: Side, quantity: Decimal) -> Order {
    Order {
        id: OrderId(id),
        side,
        kind: EntryKind::Market,
        price: None,
        quantity,
        bracket: Bracket::none(),
        cancel_at: None,
        flat_only: false,
        placed_ms: 0,
        role: OrderRole::Entry,
        oco: None,
        reduce_only: false,
        origin: None,
    }
}

fn entry_fill(id: u64) -> VenueEvent {
    VenueEvent::Filled(Fill {
        timestamp_ms: 1,
        agg_id: 1,
        side: Side::Buy,
        price: Decimal::from(106),
        quantity: Decimal::ONE,
        role: FillRole::Entry(OrderId(id)),
    })
}

fn bar(open: i64, close: i64) -> Bar {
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

/// A buy instance whose 3-bar ruler fires on a body-4 bar.
fn warmed() -> ArmedStrategy {
    let mut armed = ArmedStrategy::new(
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
            min_factor: "1.5".parse().expect("fixture factor"),
            max_factor: "2.5".parse().expect("fixture factor"),
            min_range: Decimal::ZERO,
        })),
    );
    armed.warm(&[bar(100, 101), bar(101, 102)]);
    armed
}

fn region() -> Option<(Region, bool)> {
    Some((Region::new(Decimal::from(100), Decimal::from(110)), true))
}

/// The order the module contract names, end to end on two instances:
/// each closed-bar command is applied and echoed to the instance that
/// issued it before the next one judges; the account consumes the next
/// print before anyone hears it; its events reach every instance, the
/// self-protection answer is applied once and echoed; and only then
/// does the next closed bar step.
#[test]
fn events_reach_every_instance_and_echo_to_their_issuer_before_bars_step() {
    let mut instances = [warmed(), warmed()];
    let mut port = RecordingPort::default();

    let cues = step_closed_bar(
        &mut instances,
        &bar(102, 106),
        3,
        |(), _| region(),
        &mut port,
        0,
    );
    assert!(cues.is_empty(), "no alarm rides a bare kernel");
    assert_eq!(
        port.take_log(),
        [
            Seen::Flat,
            Seen::Apply("buy market"),
            Seen::Flat,
            Seen::Apply("buy market"),
        ],
        "each instance read the account, then its entry went out"
    );
    // Each placement went back to the instance that asked: the first
    // order id to the first instance, the second to the second.
    for (instance, id) in instances.iter().zip([1, 2]) {
        assert_eq!(
            instance.state(),
            &ArmedState::Fired {
                order_id: Some(OrderId(id)),
                retest: false
            }
        );
    }

    // The next print fills both entries, and the first one's bracket
    // could not be priced. Only that instance owns the dropped leg —
    // its fill precedes the drop in the batch — so only it answers.
    let events = port.consume(vec![
        entry_fill(1),
        VenueEvent::BracketDropped {
            reason: RejectReason::StopLossOnWrongSide(Side::Buy),
        },
        entry_fill(2),
    ]);
    deliver_print_events(&mut instances, &events, &mut port);
    let _ = step_closed_bar(
        &mut instances,
        &bar(106, 106),
        4,
        |(), _| region(),
        &mut port,
        0,
    );

    assert_eq!(
        port.take_log(),
        [
            Seen::Print,
            Seen::Apply("close position"),
            Seen::Flat,
            Seen::Flat,
        ],
        "the account consumed the print first, the close was applied \
             once, and only then did the next bar step"
    );
    assert_eq!(
        instances[0].state(),
        &ArmedState::Disarmed {
            reason: DisarmReason::ProtectionDropped
        }
    );
    assert_eq!(
        instances[1].state(),
        &ArmedState::Done,
        "the second instance heard the same batch — its entry filled, \
             so the flat account the next bar saw completed its one shot"
    );
}

/// An unresolvable region holds fire on a bar that would have fired,
/// and the instance is still asked — the ruler is fed every close.
#[test]
fn an_unresolved_placement_holds_fire_on_the_inactive_stand_in() {
    let mut instances = [warmed()];
    let mut port = RecordingPort::default();
    let mut asked = Vec::new();
    let _ = step_closed_bar(
        &mut instances,
        &bar(102, 106),
        7,
        |(), slot| {
            asked.push(slot);
            None::<(Region, bool)>
        },
        &mut port,
        0,
    );
    assert_eq!(asked, [7], "the region is resolved for the bar's own slot");
    assert_eq!(port.take_log(), [Seen::Flat], "nothing fired");
    assert_eq!(instances[0].state(), &ArmedState::Armed);
    let (stand_in, active) = placement_or_hold(None::<&(Region, bool)>);
    assert!(!active);
    assert_eq!(
        stand_in.reach(Side::Buy, &bar(102, 106)),
        crate::Reach::Missed("placement not resolved"),
        "the stand-in admits nothing even if read past the inactive gate"
    );
}

/// Two instances armed on one rectangle step in creation order and
/// fire independently: each gets its own order id, a fill moves only
/// its owner, and deleting the drawing sweeps only the entry still
/// pending — the filled one's position stays the trader's.
#[test]
fn two_instances_on_one_drawing_fire_independently() {
    use crate::anchors::{AlarmMark, StrategyAnchors};
    use crate::presets::StoredPreset;

    let riding = |preset: &str| AnchoredInstance {
        drawing: 1_u64,
        preset: preset.to_owned(),
        spec: StoredPreset::starting_point(Side::Buy),
        armed: warmed(),
        alarm: None,
        cue: Cue::default(),
        mark: AlarmMark::Quiet,
    };
    let mut anchors = StrategyAnchors::default();
    anchors.arm(riding("first"));
    anchors.arm(riding("second"));
    let mut port = RecordingPort::default();

    let _ = step_closed_bar(
        &mut anchors.instances,
        &bar(102, 106),
        3,
        |drawing, _| region().filter(|_| drawing == 1),
        &mut port,
        0,
    );
    for (instance, id) in anchors.instances.iter().zip([1, 2]) {
        assert_eq!(
            instance.armed.state(),
            &ArmedState::Fired {
                order_id: Some(OrderId(id)),
                retest: false
            },
            "{} fired with its own order, in creation order",
            instance.preset
        );
    }

    let events = port.consume(vec![entry_fill(1)]);
    deliver_print_events(&mut anchors.instances, &events, &mut port);
    assert_eq!(anchors.instances[0].armed.state(), &ArmedState::InPosition);
    assert_eq!(
        anchors.instances[1].armed.state(),
        &ArmedState::Fired {
            order_id: Some(OrderId(2)),
            retest: false
        },
        "the first instance's fill is not the second's"
    );

    assert_eq!(
        anchors.remove_for_drawing(1),
        vec![Command::CancelOrder { id: OrderId(2) }],
        "deleting the drawing disarms both, sweeping the pending entry"
    );
    assert!(anchors.is_empty());
}
