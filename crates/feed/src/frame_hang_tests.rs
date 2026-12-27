use super::*;

const LIMITS: Limits = Limits {
    poll: Duration::from_secs(1),
    stuck_after: Duration::from_secs(5),
};

const NOTHING: [Finding; 0] = [];

/// What `polls` looks, each `gap` of told time after the last, find.
fn look_every(gap: Duration, polls: u32, watch: &mut Watch, heartbeat: &Heartbeat) -> Vec<Finding> {
    let beat = heartbeat.0.load(Ordering::Relaxed);
    (0..polls)
        .filter_map(|_| watch.look(beat, gap, LIMITS))
        .collect()
}

/// The same, a second apart.
fn look(polls: u32, watch: &mut Watch, heartbeat: &Heartbeat) -> Vec<Finding> {
    look_every(Duration::from_secs(1), polls, watch, heartbeat)
}

#[test]
fn a_window_between_frames_is_never_stuck() {
    for last in [None, Some(Call::Logic), Some(Call::Ui)] {
        let (heartbeat, mut watch) = (Heartbeat::new(), Watch::default());
        if let Some(call) = last {
            drop(heartbeat.begin(call));
        }
        let found = look(10_000, &mut watch, &heartbeat);
        assert_eq!(found, NOTHING, "idle after {last:?}");
    }
}

#[test]
fn a_minimised_window_ticking_now_and_then_is_never_stuck() {
    let (heartbeat, mut watch) = (Heartbeat::new(), Watch::default());
    for _ in 0..100 {
        drop(heartbeat.begin(Call::Logic));
        assert_eq!(look(20, &mut watch, &heartbeat), NOTHING);
    }
}

#[test]
fn many_short_calls_are_not_one_long_one() {
    let (heartbeat, mut watch) = (Heartbeat::new(), Watch::default());
    for _ in 0..100 {
        // Every look finds a call under way, each time another one.
        let _call = heartbeat.begin(Call::Ui);
        assert_eq!(look(1, &mut watch, &heartbeat), NOTHING);
    }
}

#[test]
fn a_stuck_call_is_told_once_and_once_more_when_it_ends() {
    for call in [Call::Logic, Call::Ui] {
        let (heartbeat, mut watch) = (Heartbeat::new(), Watch::default());
        let under_way = heartbeat.begin(call);
        // The first look only learns that the call began.
        let early = look(5, &mut watch, &heartbeat);
        assert_eq!(early, NOTHING, "{call:?} under the limit");
        let stuck = Finding::Stuck(call, Duration::from_secs(5));
        assert_eq!(look(60, &mut watch, &heartbeat), [stuck]);
        drop(under_way);
        let ended = Finding::Ended(call, Duration::from_secs(65));
        assert_eq!(look(60, &mut watch, &heartbeat), [ended]);
    }
}

#[test]
fn a_machine_that_slept_inside_a_frame_is_not_a_hang() {
    let (heartbeat, mut watch) = (Heartbeat::new(), Watch::default());
    let _call = heartbeat.begin(Call::Ui);
    assert_eq!(look(2, &mut watch, &heartbeat), NOTHING);
    let night = Duration::from_secs(36_000);
    assert_eq!(look_every(night, 1, &mut watch, &heartbeat), NOTHING);
}

#[test]
fn the_line_names_the_call_and_the_time() {
    let held = Duration::from_millis(5_100);
    assert_eq!(
        Finding::Stuck(Call::Logic, held).to_string(),
        "has been stuck in the frame's `logic` call for about 5 s"
    );
    assert_eq!(
        Finding::Ended(Call::Ui, held).to_string(),
        "came out of the frame's `ui` call after about 5 s"
    );
}

#[test]
fn the_thread_records_a_stuck_call_and_ends_when_stopped() {
    static BEAT: Heartbeat = Heartbeat::new();
    const PATIENCE: Duration = Duration::from_secs(10);
    let limits = Limits {
        poll: Duration::from_millis(1),
        stuck_after: Duration::from_millis(5),
    };
    let (found, findings) = channel();
    let watchdog = Watchdog::watch(&BEAT, limits, move |finding| {
        let _ = found.send(finding);
    })
    .expect("the thread starts");
    let call = BEAT.begin(Call::Ui);
    let stuck = findings.recv_timeout(PATIENCE);
    assert!(matches!(stuck, Ok(Finding::Stuck(Call::Ui, _))));
    drop(call);
    // The look a stop asks for sees the end, if no earlier one did.
    watchdog.stop();
    let ended = findings.recv_timeout(PATIENCE);
    assert!(matches!(ended, Ok(Finding::Ended(Call::Ui, _))));
    assert_eq!(
        findings.recv_timeout(PATIENCE),
        Err(RecvTimeoutError::Disconnected),
        "the thread is gone"
    );
}
