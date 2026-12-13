use super::*;
use crate::sound::AlertSound;
use crate::{ForceParams, ForceTrigger, Rearm, Region, StrategyParams};
use quantick_engine::Side;
use rust_decimal::Decimal;

/// The window anchors to its drawing id; any copyable key will do here.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct DrawingId(u64);

type AnchoredInstance = super::AnchoredInstance<DrawingId>;
type StrategyAnchors = super::StrategyAnchors<DrawingId>;

fn instance(drawing: DrawingId) -> AnchoredInstance {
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
                on_break: crate::BreakPolicy::Ignore,
                execution: Execution::Paper,
                bracket: None,
            },
            Box::new(ForceTrigger::new(ForceParams::default_band())),
        ),
        alarm: None,
        cue: Cue::default(),
        mark: AlarmMark::Quiet,
    }
}

#[test]
fn instances_stack_on_a_drawing_and_orphans_die_with_their_drawing() {
    let mut anchors = StrategyAnchors::default();
    anchors.arm(instance(DrawingId(1)));
    anchors.arm(instance(DrawingId(2)));
    anchors.arm(instance(DrawingId(1)));
    assert_eq!(
        anchors.instances.len(),
        3,
        "re-arming stacked, not replaced"
    );
    assert_eq!(anchors.on_drawing(DrawingId(1)).count(), 2);

    let cleanup = anchors.drop_orphans(|id| id == DrawingId(2));
    assert_eq!(anchors.instances.len(), 1);
    assert_eq!(anchors.instances[0].drawing, DrawingId(2));
    assert!(cleanup.is_empty(), "armed instances have nothing pending");

    let cleanup = anchors.remove_for_drawing(DrawingId(2));
    assert!(anchors.is_empty());
    assert!(cleanup.is_empty());
}

/// An instance on `drawing` whose entry `order` is still pending: a
/// 3-bar ruler that fired on the third bar (body 4 over average 2).
fn pending(drawing: DrawingId, order: u64) -> AnchoredInstance {
    use quantick_trading::{Bracket, EntryKind, Order, OrderId, VenueEvent};

    let mut riding = instance(drawing);
    riding.armed = ArmedStrategy::new(
        riding.armed.params().clone(),
        Box::new(ForceTrigger::new(ForceParams {
            window: 3,
            min_factor: "1.5".parse().expect("fixture"),
            max_factor: "2.5".parse().expect("fixture"),
            min_range: Decimal::ZERO,
        })),
    );
    let region = Region::new(Decimal::from(100), Decimal::from(110));
    let _ = (riding.armed).on_closed_bar(&test_bar(100, 101), &region, true, true);
    let _ = (riding.armed).on_closed_bar(&test_bar(101, 102), &region, true, true);
    let commands = (riding.armed).on_closed_bar(&test_bar(102, 106), &region, true, true);
    assert_eq!(commands.len(), 1, "the fixture fires: {commands:?}");
    let _ = riding.armed.on_sim_events(&[VenueEvent::Placed(Order {
        id: OrderId(order),
        side: Side::Buy,
        kind: EntryKind::Market,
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
    riding
}

/// An instance whose entry is still pending leaves a cancel behind when
/// its drawing (and with it the badge) goes away — a resting bot order
/// with no bot is the one thing removal must not orphan.
#[test]
fn removal_sweeps_the_pending_entry() {
    use quantick_trading::Command;
    use quantick_trading::OrderId;

    let mut anchors = StrategyAnchors::default();
    anchors.arm(pending(DrawingId(3), 11));
    let cleanup = anchors.remove_for_drawing(DrawingId(3));
    assert_eq!(
        cleanup,
        vec![Command::CancelOrder { id: OrderId(11) }],
        "removing the bot sweeps its pending entry"
    );
    assert!(anchors.is_empty());
}

/// Deleting a drawing takes every instance riding it, and sweeps each
/// one's pending entry in creation order — never only the first bot's,
/// and never a bot on another drawing.
#[test]
fn deleting_a_drawing_disarms_every_instance_on_it() {
    use quantick_trading::Command;
    use quantick_trading::OrderId;

    let mut anchors = StrategyAnchors::default();
    anchors.arm(pending(DrawingId(5), 21));
    anchors.arm(pending(DrawingId(6), 31));
    anchors.arm(pending(DrawingId(5), 22));
    let cleanup = anchors.drop_orphans(|id| id != DrawingId(5));
    assert_eq!(
        cleanup,
        vec![
            Command::CancelOrder { id: OrderId(21) },
            Command::CancelOrder { id: OrderId(22) },
        ],
    );
    assert_eq!(anchors.instances.len(), 1, "the other drawing's bot stays");
    assert_eq!(anchors.instances[0].drawing, DrawingId(6));

    anchors.arm(pending(DrawingId(6), 32));
    let cleanup = anchors.remove_for_drawing(DrawingId(6));
    assert_eq!(
        cleanup,
        vec![
            Command::CancelOrder { id: OrderId(31) },
            Command::CancelOrder { id: OrderId(32) },
        ],
    );
    assert!(anchors.is_empty());
}

/// The drawing's one badge speaks for the instance with the most urgent
/// news — newest among equals — and counts every rider; the stack says
/// which of the drawing's verbs reach anyone.
#[test]
fn the_badge_speaks_for_the_most_urgent_instance_and_counts_the_stack() {
    let mut anchors = StrategyAnchors::default();
    let mut older = pending(DrawingId(1), 7);
    older.preset = "older".to_owned();
    anchors.arm(older);
    anchors.arm(instance(DrawingId(2)));
    let mut newer = instance(DrawingId(1));
    newer.preset = "newer".to_owned();
    anchors.arm(newer);
    let badges: Vec<_> = anchors.stacks().iter().map(Stack::badge).collect();
    assert_eq!(
        badges,
        ["⚡×2 older · fired", "⚡ test"],
        "an order in flight outranks a newer plain watcher"
    );

    // A signal on the plain watcher still loses to the order in
    // flight; once that ends, the signal speaks.
    anchors.instances[2].mark = AlarmMark::Confirmed;
    let stack = anchors.stack(DrawingId(1)).expect("two ride it");
    assert_eq!(stack.badge(), "⚡×2 older · fired");
    assert!(stack.disarmable, "the plain watcher can be disarmed");
    assert!(!stack.rearmable);
    let _ = anchors.instances[0].armed.disarm(DisarmReason::User);
    assert_eq!(
        anchors.stack(DrawingId(1)).expect("two ride it").badge(),
        "⚡×2 newer · signal"
    );

    // With none watching, the newest ended one speaks.
    let _ = anchors.instances[2].armed.disarm(DisarmReason::User);
    let stack = anchors.stack(DrawingId(1)).expect("two ride it");
    assert_eq!(stack.badge(), "⚡×2 newer · disarmed · signal");
    assert!(!stack.disarmable);
    assert!(stack.rearmable);
}

/// A sibling stopped by something the trader did not ask for keeps the
/// badge over a plain watcher: its reason is the lesson, and a badge
/// naming only the watcher would leave the Re-arm entry restarting it
/// blind.
#[test]
fn an_unasked_stop_outranks_a_plain_watcher_on_the_badge() {
    let mut anchors = StrategyAnchors::default();
    anchors.arm(instance(DrawingId(1)));
    let mut newer = instance(DrawingId(1));
    newer.preset = "newer".to_owned();
    anchors.arm(newer);
    let _ = (anchors.instances[0].armed).disarm(DisarmReason::EntryCancelled);
    let stack = anchors.stack(DrawingId(1)).expect("two ride it");
    assert_eq!(stack.badge(), "⚡×2 test · entry cancelled");
    assert!(stack.disarmable && stack.rearmable);

    // The trader's own Disarm is no news: the watcher speaks again.
    let _ = (anchors.instances[0].armed).disarm(DisarmReason::User);
    let stack = anchors.stack(DrawingId(1)).expect("two ride it");
    assert_eq!(stack.badge(), "⚡×2 newer");
}

#[test]
fn disarm_all_names_the_reason_and_watching_counts_live_states() {
    let mut anchors = StrategyAnchors::default();
    anchors.arm(instance(DrawingId(1)));
    anchors.arm(instance(DrawingId(2)));
    assert_eq!(anchors.watching(), 2);

    let cleanup = anchors.disarm_all(DisarmReason::TimelineReset);
    assert!(
        cleanup.is_empty(),
        "the simulator's reset owns those cancellations"
    );
    assert_eq!(anchors.watching(), 0);
    for i in &anchors.instances {
        assert_eq!(
            i.armed.state(),
            &ArmedState::Disarmed {
                reason: DisarmReason::TimelineReset
            }
        );
    }
}

/// A 3-bar force ruler on a buy region, with the alarm the test asks
/// for. The tape below is the one every other fixture here uses:
/// bodies 1, 1, then 4 — ratio 2, closing inside the region.
fn alarming_instance(
    when: crate::AlarmWhen,
    repeat: crate::RepeatPolicy,
    cue: Cue,
) -> AnchoredInstance {
    let mut instance = instance(DrawingId(9));
    instance.armed = ArmedStrategy::new(
        StrategyParams {
            side: Side::Buy,
            quantity: Decimal::ONE,
            tp_mult: Decimal::ONE,
            sl_mult: Decimal::ONE,
            rearm: Rearm::Auto,
            on_break: crate::BreakPolicy::Ignore,
            execution: Execution::Paper,
            bracket: None,
        },
        Box::new(ForceTrigger::new(ForceParams {
            window: 3,
            min_factor: "1.5".parse().expect("fixture"),
            max_factor: "2.5".parse().expect("fixture"),
            min_range: Decimal::ZERO,
        })),
    );
    instance.alarm = Some(SignalAlarm::new(crate::AlarmParams { when, repeat }));
    instance.cue = cue;
    instance
}

fn test_bar(open: i64, close: i64) -> Bar {
    Bar {
        open_time: 0,
        close_time: 0,
        open: Decimal::from(open),
        high: Decimal::from(open.max(close) + 1),
        low: Decimal::from(open.min(close) - 1),
        close: Decimal::from(close),
        buy_volume: Decimal::ONE,
        sell_volume: Decimal::ONE,
        trade_count: 2,
    }
}

fn test_progress(done: i64, target: i64) -> Option<BarProgress> {
    Some(BarProgress {
        done: Decimal::from(done),
        target: Decimal::from(target),
    })
}

/// The whole chain, end to end: a closed force bar inside the region
/// asks for the sound the preset named, exactly once, and the chart is
/// told the signal is a confirmed one.
#[test]
fn a_closed_signal_bar_asks_for_the_preset_s_own_sound() {
    let region = Region::new(Decimal::from(100), Decimal::from(110));
    let mut instance = alarming_instance(
        crate::AlarmWhen::OnClose,
        crate::RepeatPolicy::OncePerBar,
        Cue::whole(AlertSound::Critical),
    );
    for warm in [test_bar(100, 101), test_bar(101, 102)] {
        instance.armed.on_closed_bar(&warm, &region, true, true);
        assert_eq!(
            instance.alarm_on_closed_bar(0),
            None,
            "a quiet bar is quiet"
        );
        assert_eq!(instance.mark, AlarmMark::Quiet);
    }
    instance
        .armed
        .on_closed_bar(&test_bar(102, 106), &region, true, true);
    assert_eq!(
        instance.alarm_on_closed_bar(0),
        Some(Cue::whole(AlertSound::Critical)),
        "the signal bar plays the sound the preset named"
    );
    assert_eq!(instance.mark, AlarmMark::Confirmed);
    // A trading instance shows both halves: the order it placed and the
    // signal that placed it. They are separate facts, and the badge
    // does not collapse one into the other.
    assert_eq!(badge_text(&instance, 1), "⚡ test · fired · signal");
}

/// The head start, and its honest label: the alarm sounds on a bar that
/// has not closed, the badge says "preview", and when the bar closes
/// without the signal the chart withdraws it — silently, because the
/// trader already heard that alarm.
#[test]
fn a_previewed_signal_that_does_not_hold_is_withdrawn_without_a_second_sound() {
    let region = Region::new(Decimal::from(100), Decimal::from(110));
    let mut instance = alarming_instance(
        crate::AlarmWhen::at_share(Decimal::new(70, 2)),
        crate::RepeatPolicy::OncePerBar,
        Cue::whole(AlertSound::Exclamation),
    );
    for warm in [test_bar(100, 101), test_bar(101, 102)] {
        instance.armed.on_closed_bar(&warm, &region, true, true);
        let _ = instance.alarm_on_closed_bar(0);
    }

    // The bar forming toward a force close: at 60% nothing is judged,
    // at 70% the alarm speaks.
    let forming = test_bar(102, 106);
    assert_eq!(
        instance.alarm_on_forming_bar(&forming, &region, true, test_progress(1200, 2000), 0),
        None,
        "before the share, not a sound and not a judgement"
    );
    assert_eq!(instance.mark, AlarmMark::Quiet);
    assert_eq!(
        instance.alarm_on_forming_bar(&forming, &region, true, test_progress(1400, 2000), 0),
        Some(Cue::whole(AlertSound::Exclamation))
    );
    assert_eq!(instance.mark, AlarmMark::Preview);
    assert_eq!(badge_text(&instance, 1), "⚡ test · signal (preview)");

    // The bar keeps forming and gives the force back: it closes as an
    // ordinary small body.
    let closed = test_bar(102, 103);
    instance.armed.on_closed_bar(&closed, &region, true, true);
    assert_eq!(
        instance.alarm_on_closed_bar(0),
        None,
        "withdrawing a signal is shown, never played"
    );
    assert_eq!(instance.mark, AlarmMark::Faded);
    assert_eq!(badge_text(&instance, 1), "⚡ test · preview did not hold");
}

/// An alarm-only instance says so on its badge. Its state never leaves
/// `Armed`, so the state alone would read as an ordinary bot the trader
/// is still waiting on an order from.
#[test]
fn an_alarm_only_badge_says_it_will_never_place_an_order() {
    let mut instance = alarming_instance(
        crate::AlarmWhen::OnClose,
        crate::RepeatPolicy::OncePerBar,
        Cue::whole(AlertSound::default()),
    );
    instance.armed = ArmedStrategy::new(
        StrategyParams {
            execution: Execution::AlarmOnly,
            ..instance.armed.params().clone()
        },
        Box::new(ForceTrigger::new(ForceParams::default_band())),
    );
    assert!(instance.alarm_only());
    assert_eq!(badge_text(&instance, 1), "⚡ test · alarm only");
    instance.mark = AlarmMark::Confirmed;
    assert_eq!(badge_text(&instance, 1), "⚡ test · alarm only · signal");

    // "alarm only" is a clause beside the state, never instead of it:
    // such an instance is not pinned to `Armed`, and the badge is the
    // one surface that would tell the trader their watcher is dead.
    let _ = instance.armed.disarm(DisarmReason::User);
    assert_eq!(
        badge_text(&instance, 1),
        "⚡ test · alarm only · disarmed · signal"
    );
}

/// The Disarm entry says "stop watching", and the alarm is bound by
/// that word. Every other silence in this feature is about capacity —
/// a busy account, a spent one shot — and deliberately does not
/// silence the alarm; a disarm is the trader saying stop, and a chart
/// that keeps beeping under a badge reading `disarmed` is the button
/// lying to them.
#[test]
fn a_disarmed_instance_stops_alarming_on_every_path() {
    let region = Region::new(Decimal::from(100), Decimal::from(110));
    let mut instance = alarming_instance(
        crate::AlarmWhen::at_share(Decimal::new(70, 2)),
        crate::RepeatPolicy::OncePerBar,
        Cue::whole(AlertSound::Critical),
    );
    for warm in [test_bar(100, 101), test_bar(101, 102)] {
        instance.armed.on_closed_bar(&warm, &region, true, true);
        let _ = instance.alarm_on_closed_bar(0);
    }
    // It speaks while it is armed — so the silence below is the disarm
    // and not a fixture that never qualified.
    let forming = test_bar(102, 106);
    assert_eq!(
        instance.alarm_on_forming_bar(&forming, &region, true, test_progress(1400, 2000), 0),
        Some(Cue::whole(AlertSound::Critical))
    );
    assert_eq!(instance.mark, AlarmMark::Preview);

    let _ = instance.armed.disarm(DisarmReason::User);
    // The standing preview goes with it: no close is coming that could
    // withdraw it, so leaving the word on the badge would strand it.
    assert_eq!(instance.alarm_on_closed_bar(1), None);
    assert_eq!(instance.mark, AlarmMark::Quiet);

    // And it stays silent on both paths, however well the tape qualifies.
    instance
        .armed
        .on_closed_bar(&test_bar(106, 107), &region, true, true);
    assert_eq!(instance.alarm_on_closed_bar(2), None);
    let second = test_bar(107, 111);
    assert_eq!(
        instance.alarm_on_forming_bar(&second, &region, true, test_progress(1900, 2000), 3),
        None
    );
    assert_eq!(instance.mark, AlarmMark::Quiet);
}

/// A rebuilt series takes the alarm's cooldown and its outstanding
/// preview with it — both were counted against a tape that is gone.
#[test]
fn a_series_changing_disarm_resets_the_alarms_too() {
    let mut anchors = StrategyAnchors::default();
    let mut instance = alarming_instance(
        crate::AlarmWhen::at_share(Decimal::new(70, 2)),
        crate::RepeatPolicy::Cooldown { millis: 30_000 },
        Cue::whole(AlertSound::default()),
    );
    instance.mark = AlarmMark::Preview;
    anchors.arm(instance);

    let _ = anchors.disarm_all(DisarmReason::TimelineReset);
    assert_eq!(anchors.instances[0].mark, AlarmMark::Quiet);
    assert!(
        !anchors.instances[0]
            .alarm
            .as_ref()
            .expect("the alarm is still attached")
            .preview_outstanding()
    );

    // A disarm that did *not* rebuild the series leaves the cooldown
    // alone: the tape it was counted against is still the tape.
    anchors.instances[0].mark = AlarmMark::Preview;
    let _ = anchors.disarm_all(DisarmReason::User);
    assert_eq!(anchors.instances[0].mark, AlarmMark::Preview);
}
