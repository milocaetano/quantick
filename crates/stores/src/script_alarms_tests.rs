use super::*;
use quantick_engine::bar_registry::BUILTIN_BARS;
use std::path::Path;

fn bars(config: &str) -> BarConfiguration {
    BUILTIN_BARS.parse(config).expect("a built-in bar")
}

fn alarm(tag: u64, title: &str) -> ScriptAlarm {
    ScriptAlarm {
        tag,
        indicator: "Renko POC flip".to_owned(),
        bar_close_ms: 1,
        alert: FiredAlert {
            title: title.to_owned(),
            message: title.to_owned(),
        },
    }
}

#[test]
fn an_alarm_keeps_the_market_and_chart_its_bar_closed_on() {
    let mut labels = AlarmLabels::default();
    let (renko, minute) = (bars("renko:6"), bars("time:1m"));
    let live = SourceRef::Live("mt5");
    let win = labels.tag(live, "WINZ25", renko);
    let win_minute = labels.tag(live, "WINZ25", minute);
    assert_ne!(win, win_minute, "each chart has its own label");
    assert_eq!(labels.tag(live, "WINZ25", renko), win, "same chart again");
    let wdo = labels.tag(live, "WDOZ25", renko);
    let recording = SourceRef::Replay(Path::new("s.qtr"));
    let replay = labels.tag(recording, "WINV25", renko);
    assert_eq!(labels.tag(recording, "WINV25", renko), replay);
    assert_ne!(win, wdo);

    // Raised on WINZ25's renko chart but arriving after two switches.
    let raised = labels.raise(alarm(win, "a")).expect("a recent tag");
    assert_eq!(raised.symbol, "WINZ25");
    assert_eq!(raised.chart, "Renko 6");
    assert_eq!(raised.source, live.to_context());
    let raised = labels.raise(alarm(win_minute, "a")).expect("a recent tag");
    assert_eq!(raised.chart, "1m");
    let raised = labels.raise(alarm(replay, "b")).expect("a recent tag");
    assert_eq!(
        (raised.symbol.as_str(), raised.source),
        (
            "WINV25",
            SourceContext::Replay {
                recording: "s.qtr".to_owned()
            }
        )
    );
    assert_eq!(labels.raise(alarm(99, "c")), None, "an unknown tag");
}

#[test]
fn only_the_last_used_labels_are_remembered() {
    let mut labels = AlarmLabels::default();
    let live = SourceRef::Live("mt5");
    let (first, kept) = (bars("renko:6"), bars("time:1m"));
    let forgotten = labels.tag(live, "S0", first);
    let in_use = labels.tag(live, "S0", kept);
    for i in 1..LABELS_KEPT {
        labels.tag(live, &format!("S{i}"), first);
        // A pane still printing stays recent however many others came.
        assert_eq!(labels.tag(live, "S0", kept), in_use);
    }
    assert_eq!(labels.raise(alarm(forgotten, "a")), None);
    assert!(labels.raise(alarm(in_use, "a")).is_some());
}

fn raised(title: &str) -> Raised {
    Raised {
        source: SourceRef::Live("mt5").to_context(),
        symbol: "WINZ25".to_owned(),
        chart: "Renko 6".to_owned(),
        alarm: alarm(1, title),
    }
}

fn entry(log: &mut ScriptAlarmLog, raised: Raised) -> ScriptAlarmEntry {
    log.record([raised], 0).remove(0)
}

#[test]
fn sequences_increase_and_the_oldest_leaves_first() {
    let mut log = ScriptAlarmLog::default();
    let first = entry(&mut log, raised("a"));
    entry(&mut log, raised("b"));
    assert_eq!(first.sequence, 1);
    assert_eq!(first.notice(), "WINZ25 Renko 6 · Renko POC flip: a");
    let after: Vec<_> = log.after(Some(1)).map(|e| e.sequence).collect();
    assert_eq!(after, [2]);
    assert_eq!(log.oldest_sequence(), 1);

    for _ in 0..SCRIPT_ALARM_CAPACITY {
        entry(&mut log, raised("c"));
    }
    assert_eq!(log.after(None).count(), SCRIPT_ALARM_CAPACITY);
    assert_eq!(log.oldest_sequence(), 3);
    assert_eq!(log.last_sequence(), 2 + SCRIPT_ALARM_CAPACITY as u64);
}

#[test]
fn the_notice_names_the_chart_the_message_and_a_replay() {
    let mut log = ScriptAlarmLog::default();
    let mut flip = raised("Bull flip");
    flip.alarm.alert.message = "POC above".to_owned();
    flip.source = SourceRef::Replay(Path::new("session.qtr")).to_context();
    assert_eq!(
        entry(&mut log, flip).notice(),
        "WINZ25 Renko 6 · Renko POC flip: Bull flip — POC above (replay)"
    );
}

#[test]
fn the_first_alarm_rings_at_once_and_a_burst_waits_out_the_gap() {
    let mut log = ScriptAlarmLog::default();
    assert_eq!(log.ring(0), None, "nothing to ring");

    entry(&mut log, raised("a"));
    let lead = "WINZ25 Renko 6 · Renko POC flip: a";
    assert_eq!(
        log.ring(10).as_deref(),
        Some(lead),
        "the first rings at once"
    );
    assert_eq!(log.ring(11), None, "and only once");

    // Three more inside the gap: silent, yet all recorded.
    for (title, at) in [("b", 500), ("c", 1_200), ("d", 2_000)] {
        entry(&mut log, raised(title));
        assert_eq!(log.ring(at), None, "{title} waits");
    }
    assert_eq!(log.after(None).count(), 4, "every alarm is kept");
    assert_eq!(log.ring(10 + RING_GAP_MS - 1), None, "the gap is not over");

    // The gap passes with no new alarm: one ring names the newest.
    let fold = "WINZ25 Renko 6 · Renko POC flip: d (+2)";
    assert_eq!(log.ring(10 + RING_GAP_MS).as_deref(), Some(fold));
    assert_eq!(log.ring(10 + 2 * RING_GAP_MS), None, "nothing left to ring");

    // After a quiet gap the next alarm rings at once again.
    entry(&mut log, raised("e"));
    let next = log.ring(10 + 2 * RING_GAP_MS + 1);
    assert_eq!(next.as_deref(), Some("WINZ25 Renko 6 · Renko POC flip: e"));
}

#[test]
fn alarms_landing_in_one_frame_ring_once_naming_the_newest() {
    let mut log = ScriptAlarmLog::default();
    // Two panes close bars on the same print: one delivery, one ring.
    log.record([raised("Bull flip"), raised("Bear flip")], 0);
    let ring = log.ring(0);
    let fold = "WINZ25 Renko 6 · Renko POC flip: Bear flip (+1)";
    assert_eq!(ring.as_deref(), Some(fold));
    assert_eq!(log.ring(RING_GAP_MS), None, "both were told");
}
