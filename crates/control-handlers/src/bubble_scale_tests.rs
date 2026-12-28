//! The size rule and `orderflow.bubbles.size.set` through a fake config door:
//! the rule decides before anything is set, and a refused call edits nothing.

use super::*;
use crate::test_support::FakeDoor;
use quantick_control::wire::WireU64;
use quantick_control_host::authority::spec_descriptor;
use quantick_control_wire::bubble_scale::BubbleScaleResult;
use quantick_engine::bar_registry::{
    BarConfiguration,
    definitions::{TICK, TIME},
};
use quantick_orderflow::{HeatmapConfig, LaneView};
use quantick_session::pane_stack::TabPane;
use quantick_session::tab::test_support::TestPane;
use serde_json::Value;
use serde_json::json;

const T: bool = true;
const F: bool = false;

/// Every combination of the four facts, with the answers written from the
/// product rule rather than computed: candle bubbles may be sized on a tick
/// chart that draws them beside its candles (not Tape alone); Tape bubbles
/// wherever the tape draws them; neither target reads the other's facts.
/// Columns: tick chart, candle bubbles on, Tape alone, tape bubbles drawn
/// => (candle sizable, tape sizable).
const RULE: [([bool; 4], (bool, bool)); 16] = [
    ([F, F, F, F], (F, F)),
    ([T, F, F, F], (F, F)),
    ([F, T, F, F], (F, F)),
    ([T, T, F, F], (T, F)),
    ([F, F, T, F], (F, F)),
    ([T, F, T, F], (F, F)),
    ([F, T, T, F], (F, F)),
    ([T, T, T, F], (F, F)),
    ([F, F, F, T], (F, T)),
    ([T, F, F, T], (F, T)),
    ([F, T, F, T], (F, T)),
    ([T, T, F, T], (T, T)),
    ([F, F, T, T], (F, T)),
    ([T, F, T, T], (F, T)),
    ([F, T, T, T], (F, T)),
    ([T, T, T, T], (F, T)),
];

#[test]
fn candle_size_needs_a_tick_chart_drawing_candle_bubbles_and_tape_size_needs_tape_bubbles() {
    for ([tick_chart, candle_bubbles, tape_only, tape_bubbles], (candle, tape)) in RULE {
        let pane = BubbleScalePane {
            tick_chart,
            candle_bubbles,
            tape_only,
            tape_bubbles,
        };
        for (target, expected) in [
            (BubbleScaleTarget::Candle, candle),
            (BubbleScaleTarget::Tape, tape),
        ] {
            assert_eq!(pane.may_scale(target), expected, "{pane:?} {target:?}");
            assert_eq!(pane.admit(target).is_ok(), expected, "{pane:?} {target:?}");
        }
    }
    let volume_chart = BubbleScalePane {
        candle_bubbles: true,
        tape_bubbles: true,
        ..BubbleScalePane::default()
    };
    assert_eq!(
        volume_chart.admit(BubbleScaleTarget::Candle),
        Err(ScaleRefusal::NotTickChart)
    );
}

/// Each refusal names the precondition it fails and the step that meets it,
/// so an agent branches on `violated_precondition`, never on the message.
#[test]
fn size_set_refusals_name_the_precondition_and_the_step_that_meets_it() {
    for (facts, target, precondition) in [
        (
            BubbleScalePane {
                tick_chart: false,
                ..ALL
            },
            "candle",
            TICK_CHART_PRECONDITION,
        ),
        (
            BubbleScalePane {
                candle_bubbles: false,
                ..ALL
            },
            "candle",
            DISPLAY_ACTIVE_PRECONDITION,
        ),
        (
            BubbleScalePane {
                tape_bubbles: false,
                ..ALL
            },
            "tape",
            DISPLAY_ACTIVE_PRECONDITION,
        ),
    ] {
        let mut door = drawing(facts);
        let error = call(Some(&mut door), facts.tick_chart, target, json!("2")).unwrap_err();
        assert_eq!(
            error
                .context
                .violated_precondition
                .as_ref()
                .map(|id| id.as_str()),
            Some(precondition),
            "{facts:?} {target}"
        );
        assert!(!error.retryable, "{facts:?} {target}");
        assert_eq!(error.context.next_steps.len(), 1, "{facts:?} {target}");
    }
    let descriptor = spec_descriptor::<BubbleScaleInput, BubbleScaleResult>(&BUBBLE_SCALE);
    let declared: Vec<String> = descriptor
        .preconditions
        .iter()
        .map(|declared| declared.id.as_str().to_owned())
        .collect();
    assert_eq!(
        declared,
        [TICK_CHART_PRECONDITION, DISPLAY_ACTIVE_PRECONDITION],
        "the descriptor declares every precondition a refusal names"
    );
    assert_eq!(
        descriptor.persistence,
        quantick_control::registry::EffectPersistence::Durable,
        "a size is saved with the pane's look"
    );
}

const ALL: BubbleScalePane = BubbleScalePane {
    tick_chart: true,
    candle_bubbles: true,
    tape_only: false,
    tape_bubbles: true,
};

/// Set on `config` what `facts` says it draws.
fn draw(config: &mut HeatmapConfig, facts: BubbleScalePane) {
    config.show_aggressions = facts.candle_bubbles;
    config.live_lane.show_aggressions = facts.tape_bubbles;
    config.live_lane.set_view(if facts.tape_only {
        LaneView::TapeOnly
    } else {
        LaneView::Beside
    });
}

/// A config door whose config gives a pane exactly `facts`.
fn drawing(facts: BubbleScalePane) -> FakeDoor {
    let mut door = FakeDoor::default();
    draw(&mut door.config, facts);
    let read = BubbleScalePane::of(&door.config, facts.tick_chart);
    assert_eq!(
        read, facts,
        "the config reads back as the facts it was given"
    );
    door
}

fn call(
    door: Option<&mut dyn ConfigDoor>,
    tick_chart: bool,
    target: &str,
    scale: Value,
) -> Result<Value, ControlError> {
    let input = json!({"tab_id": "1", "pane_id": "2", "target": target, "scale": scale});
    let input: BubbleScaleInput = serde_json::from_value(input).map_err(crate::invalid)?;
    let scale = input.validated_scale()?;
    crate::call::answer(&apply(door, tick_chart, input, scale)?)
}

#[test]
fn size_set_asks_the_rule_and_the_range_before_the_pane_sets_anything() {
    let mut door = drawing(ALL);
    let texts = ["0.249", "3.001", "-1", "0", "NaN", "1.0"].map(|scale| json!(scale));
    for scale in texts.into_iter().chain([json!(2), Value::Null]) {
        assert!(
            call(Some(&mut door), true, "tape", scale.clone()).is_err(),
            "{scale}"
        );
    }
    assert_eq!(door.commits, 0);
    #[rustfmt::skip]
    let refused = [
        (BubbleScalePane { tick_chart: false, ..ALL }, "candle"),
        (BubbleScalePane { candle_bubbles: false, ..ALL }, "candle"),
        (BubbleScalePane { tape_only: true, ..ALL }, "candle"),
        (BubbleScalePane { tape_bubbles: false, ..ALL }, "tape"),
    ];
    for (facts, target) in refused {
        let mut door = drawing(facts);
        let set = call(Some(&mut door), facts.tick_chart, target, json!("2"));
        assert!(set.is_err(), "{facts:?} {target}");
        assert_eq!(
            door.commits, 0,
            "{facts:?} {target}: refused before any set"
        );
    }
    let no_view = call(None, true, "tape", json!("2")).unwrap_err();
    assert_eq!(no_view, flow_door::no_view());

    let first = call(Some(&mut door), true, "tape", json!("2")).unwrap();
    assert_eq!(first["target"], "tape");
    assert_eq!(first["scale"], "2");
    assert_eq!(first["changed"], true);
    let again = call(Some(&mut door), true, "tape", json!("2")).unwrap();
    assert_eq!(again["changed"], false);
    let candle = call(Some(&mut door), true, "candle", json!("0.5")).unwrap();
    assert_eq!(candle["scale"], "0.5");
    let kept = door.config.bubbles.display_scale;
    assert_eq!(
        [BubbleScaleTarget::Candle, BubbleScaleTarget::Tape].map(|target| kept.get(target.into())),
        [0.5, 2.0],
        "each target keeps its own gain"
    );
    let mut tape_only = drawing(BubbleScalePane {
        tape_only: true,
        ..ALL
    });
    assert_eq!(
        call(Some(&mut tape_only), true, "tape", json!("3")).unwrap()["changed"],
        true,
        "Tape alone still sizes its bubbles"
    );
}

/// A window holding one pane, counting how often a call resolved it.
struct Window {
    pane: TestPane,
    lookups: usize,
}

impl Window {
    /// The registered call on this window's pane.
    fn set(&mut self, target: &str, scale: &str) -> Result<BubbleScaleResult, ControlError> {
        let input = json!({"tab_id": "1", "pane_id": "2", "target": target, "scale": scale});
        let actor = crate::test_support::FakeWindow::assistant();
        let mut access = crate::test_support::FakeAccess::default();
        let mut cx = CallCx {
            actor: &actor,
            access: &mut access,
        };
        BubbleScale::run(serde_json::from_value(input).unwrap(), self, &mut cx)
    }
}

impl AddressedPanePort for Window {
    type Pane = TestPane;
    fn addressed_pane(&mut self, _: WireU64, _: WireU64) -> Result<&mut TestPane, ControlError> {
        self.lookups += 1;
        Ok(&mut self.pane)
    }
}

/// The registered handler checks the range before it resolves the pane, so an
/// out-of-range scale is refused whichever pane it names; then it asks the rule
/// about that pane's own bars and config.
#[test]
fn the_range_is_checked_before_the_window_resolves_the_pane() {
    let flow = |spec: BarConfiguration| {
        let mut pane = TestPane::flow(2, spec, "BTC".into());
        let door = flow_door::of(&mut pane).unwrap();
        door.edit_config(&mut |config| draw(config, ALL));
        pane
    };
    let mut window = Window {
        pane: TestPane::time(2, 60_000),
        lookups: 0,
    };
    assert!(window.set("tape", "9").is_err());
    assert_eq!(window.lookups, 0, "the range refused before any lookup");
    assert_eq!(window.set("tape", "2").unwrap_err(), flow_door::no_view());
    assert_eq!(window.lookups, 1, "the pane refused after it");

    window.pane = flow(TIME.of(60_000));
    let refused = window.set("candle", "2").unwrap_err();
    let precondition = refused.context.violated_precondition.unwrap();
    assert_eq!(precondition.as_str(), TICK_CHART_PRECONDITION);

    window.pane = flow(TICK.of(50));
    let set = window.set("candle", "2").unwrap();
    assert_eq!((set.scale.as_str(), set.changed), ("2", true));
}
