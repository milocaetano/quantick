use super::*;

const FP_A: Fingerprint = Fingerprint { view: 7, marks: 0 };
const FP_B: Fingerprint = Fingerprint { view: 8, marks: 0 };

const TARGETS: Targets = Targets {
    candles: Area {
        left: 100.0,
        top: 0.0,
        right: 1100.0,
        bottom: 400.0,
    },
    time_axis: Area {
        left: 100.0,
        top: 400.0,
        right: 1100.0,
        bottom: 420.0,
    },
};

#[test]
fn a_pan_arrives_presses_drags_and_lets_go_one_frame_each() {
    let pan = script(Gesture::Pan, TARGETS);
    assert_eq!(
        Vec::from(pan),
        vec![
            vec![HandEvent::Move { x: 400.0, y: 200.0 }],
            vec![HandEvent::Press { x: 400.0, y: 200.0 }],
            vec![HandEvent::Move { x: 560.0, y: 200.0 }],
            vec![HandEvent::Release { x: 560.0, y: 200.0 }],
        ]
    );
    let double = script(Gesture::DoubleClick, TARGETS);
    assert_eq!(double.len(), 3);
    assert!(double.iter().flatten().all(|event| match event {
        HandEvent::Move { y, .. } | HandEvent::Press { y, .. } | HandEvent::Release { y, .. } =>
            *y == 410.0,
        HandEvent::Wheel { .. } => false,
    }));
}

#[test]
fn the_hand_waits_for_targets_then_judges_each_gesture_after_its_last_event() {
    let mut hand = ScriptedHand::new(100);
    assert_eq!(hand.frame(0, None, FP_A, None), HandFrame::default());
    assert!(
        hand.frame(50, Some(16.0), FP_A, Some(TARGETS))
            .events
            .is_empty()
    );
    let frames: Vec<HandFrame> = (0..4)
        .map(|n| hand.frame(150 + n, Some(16.0), FP_A, Some(TARGETS)))
        .collect();
    assert!(frames.iter().all(|frame| frame.outcome.is_none()));
    assert_eq!(
        frames[3].events,
        vec![HandEvent::Release { x: 560.0, y: 200.0 }]
    );
    let answered = hand.frame(160, Some(16.0), FP_B, Some(TARGETS));
    assert_eq!(
        answered.outcome,
        Some(Outcome {
            gesture: Gesture::Pan,
            frames: Some(0),
            by_mark: false
        })
    );
    let summary = hand.summary();
    assert_eq!((summary.sent, summary.on_time), (1, 1));
}
