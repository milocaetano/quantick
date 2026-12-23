use super::*;

const fn ms(ms: u64) -> Duration {
    Duration::from_millis(ms)
}

fn after(measured: Option<Duration>, thread_cpu: Option<Duration>) -> FrameStart {
    FrameStart {
        measured,
        thread_cpu,
    }
}

/// One frame: its stages as `(name, window, ms)`, then the time after them.
fn frame(
    watch: &mut FrameWatch,
    at: &mut Instant,
    stages: &[(&'static str, u64, u64)],
    then: u64,
) -> Option<StalledFrame> {
    watch.window_began(0, *at);
    let stages_ms: u64 = stages.iter().map(|(_, _, took)| took).sum();
    for (name, window, took) in stages {
        *at += ms(*took);
        watch.ended(name, *window, *at);
    }
    *at += ms(then);
    watch.begin(*at, after(Some(ms(stages_ms + 5)), None))
}

fn started() -> (FrameWatch, Instant) {
    let (mut watch, at) = (FrameWatch::new(ms(0)), Instant::now());
    assert_eq!(watch.begin(at, after(None, None)), None);
    (watch, at)
}

#[test]
fn a_stalled_frame_names_what_held_it() {
    type Case = (
        &'static [(&'static str, u64, u64)],
        u64,
        Option<(&'static str, u64, u64)>,
    );
    let cases: [Case; 5] = [
        (&[("DrainSources", 0, 5), ("Canvas", 0, 8)], 3, None),
        (
            &[("LayoutSwitches", 0, 9_100)],
            3,
            Some(("LayoutSwitches", 0, 9_100)),
        ),
        (
            &[("Canvas", 0, 90), ("Canvas", 3, 150)],
            3,
            Some(("Canvas", 3, 150)),
        ),
        (&[("Canvas", 0, 8)], 900, Some((AFTER_STAGES, 0, 900))),
        (&[("Canvas", 0, 190)], 0, None),
    ];
    for (stages, then, expected) in cases {
        let (mut watch, mut at) = started();
        let stall = frame(&mut watch, &mut at, stages, then);
        let named = stall.map(|stall| (stall.slowest, stall.window, stall.slowest_time));
        let expected = expected.map(|(name, window, took)| (name, window, ms(took)));
        assert_eq!(named, expected, "{stages:?} then {then}");
        if let Some(stall) = stall {
            assert_eq!(stall.after_stages, ms(then.max(5)));
            assert_eq!(
                stall.paint,
                Some(ms(5)),
                "the toolkit's time less the stages'"
            );
        }
    }
}

#[test]
fn the_thread_time_is_the_stalled_frames_own() {
    let (mut watch, at) = (FrameWatch::new(ms(0)), Instant::now());
    watch.begin(at, after(None, Some(ms(1_000))));
    watch.window_began(0, at);
    watch.ended("Canvas", 0, at + ms(400));
    let stall = watch
        .begin(at + ms(400), after(None, Some(ms(1_030))))
        .unwrap();
    assert_eq!((stall.total, stall.thread_cpu), (ms(400), Some(ms(30))));
}

#[test]
fn a_wait_is_a_stall_only_past_a_repaint_asked_for() {
    // How soon a frame asks for the next, whether it was shown, its stage, the
    // wait, the paint in it, the stall.
    let cases = [
        ("a late frame", 16, true, 0, 900, 5, Some(884)),
        ("a frame on time", 16, true, 0, 16, 5, None),
        ("an idle window", 1_000, true, 0, 1_050, 5, None),
        ("a hidden window", 16, false, 5, 60_000, 400, None),
        ("a slow hidden tick", 16, false, 250, 100, 400, Some(250)),
        ("a slow paint", 1_000, true, 0, 1_050, 400, Some(400)),
    ];
    for (name, repaint, shown, stage, wait, paint, expected) in cases {
        let (mut watch, at) = (FrameWatch::new(ms(repaint)), Instant::now());
        watch.begin(at, after(None, None));
        if shown {
            watch.window_began(0, at);
        }
        watch.ended("DrainSources", 0, at + ms(stage));
        assert_eq!(watch.is_shown(), shown, "{name}");
        let stall = watch.begin(at + ms(stage + wait), after(Some(ms(paint)), None));
        assert_eq!(stall.map(|stall| stall.total), expected.map(ms), "{name}");
    }
}

/// Five stalls of 250 ms or more: the first speaks at once, the rest a second later.
#[test]
fn a_slow_stretch_answers_once_a_second_with_its_worst() {
    let (mut watch, mut at) = started();
    let mut answers = Vec::new();
    for took in [250, 250, 300, 250, 250] {
        answers.extend(frame(&mut watch, &mut at, &[("Canvas", 0, took)], 0));
    }
    let said: Vec<_> = answers.iter().map(|a| (a.total, a.swallowed)).collect();
    assert_eq!(said, [(ms(255), 0), (ms(305), 3)]);
}

#[test]
fn a_held_stall_is_answered_without_another() {
    let (mut watch, mut at) = started();
    assert!(frame(&mut watch, &mut at, &[("Canvas", 0, 250)], 0).is_some());
    assert!(frame(&mut watch, &mut at, &[("Dock", 0, 260)], 0).is_none());
    let later = (0..100).find_map(|_| frame(&mut watch, &mut at, &[("Canvas", 0, 10)], 0));
    assert_eq!(later.map(|stall| stall.slowest), Some("Dock"));
}
