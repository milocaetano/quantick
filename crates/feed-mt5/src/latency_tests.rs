use super::*;

/// B3: server = UTC-3, so a server stamp is three hours ahead of the UTC
/// instant it names.
const OFFSET_MS: i64 = -3 * 60 * 60 * 1000;

/// A server-time instant, from a UTC one.
fn server(utc_ms: i64) -> i64 {
    utc_ms + OFFSET_MS
}

#[test]
fn every_hop_name_fits_the_cell_that_has_to_show_it() {
    // A consumer puts this word *in place of* `arrival`, so anything wider
    // pushes a neighbouring status-bar cell off a narrow window — a defect
    // that only shows up on someone's laptop. Measured: ten characters
    // overlapped outright, eight grazed.
    for hop in LatencyHop::ALL {
        let label = hop.label();
        assert!(
            label.chars().count() <= LatencyHop::MAX_LABEL_CHARS,
            "{label:?} is too long for the readout"
        );
    }
}

#[test]
fn every_hop_is_reachable_by_the_name_it_reports() {
    // The hook that fakes a split resolves the word a script typed through
    // this list, so a name that round-trips is a state a capture can reach
    // and a typo is a refusal rather than a picture of the wrong hop.
    for hop in LatencyHop::ALL {
        assert_eq!(LatencyHop::from_label(hop.label()), Some(hop));
    }
    assert_eq!(LatencyHop::from_label("MT5 "), None, "names are exact");
    assert_eq!(LatencyHop::from_label(""), None);
}

#[test]
fn the_split_adds_up_to_the_arrival_figure_the_status_bar_shows() {
    // The whole point of the split is that it is the same number, cut. If
    // the halves ever stopped summing to the total, the trader would be
    // reading two contradictory accounts of one delay.
    let mut tracker = LatencyTracker::new();
    tracker.observe_live(server(1_000), Some(server(1_400)));
    let s = tracker.sample(2_000, OFFSET_MS).unwrap();
    assert_eq!(s.arrival_lag_ms, 1_000);
    assert_eq!(s.terminal_lag_ms, Some(400));
    assert_eq!(s.transport_lag_ms, Some(600));
    assert_eq!(
        s.terminal_lag_ms.unwrap() + s.transport_lag_ms.unwrap(),
        s.arrival_lag_ms
    );
}

#[test]
fn a_bridge_that_does_not_stamp_leaves_the_split_unavailable() {
    // Data honesty: an older bridge sends no `sent_ms`, and a zero here
    // would read as "the terminal is instant", which is a claim nobody
    // measured.
    let mut tracker = LatencyTracker::new();
    tracker.observe_live(server(1_000), None);
    let s = tracker.sample(2_000, OFFSET_MS).unwrap();
    assert_eq!(s.arrival_lag_ms, 1_000);
    assert_eq!(s.terminal_lag_ms, None);
    assert_eq!(s.transport_lag_ms, None);
    assert_eq!(s.dominant(), None);
}

#[test]
fn a_slow_tape_is_not_reported_late_for_being_slow() {
    // The regression this shape exists to prevent. A window is the prints
    // since the last sample, and on a thin tape sampled by heartbeat those
    // span seconds. Measuring the oldest of them against the sample's own
    // clock reports how *old* it is, not how late it was — an earlier
    // version did that and fired a warn on every healthy quiet symbol,
    // edge-triggered, so the matching recovery could never follow.
    let mut tracker = LatencyTracker::new();
    for i in 0..5 {
        // One print a second, each handed over 20 ms after it happened.
        let at = i * 1_000;
        tracker.observe_live(server(at), Some(server(at + 20)));
    }
    // The sample is drawn five seconds after the first print.
    let s = tracker.sample(4_030, OFFSET_MS).unwrap();
    assert_eq!(s.prints, 5);
    assert_eq!(s.arrival_lag_ms, 30, "the newest print is 30 ms behind");
    assert_eq!(s.terminal_lag_peak_ms, Some(20), "and none took longer");
    assert!(
        s.arrival_lag_ms < 1_000,
        "nothing here may report the sampling interval as delay"
    );
}

#[test]
fn the_worst_print_in_the_window_is_reported_from_the_bridge_stamps_alone() {
    // The one true peak: both stamps come from the bridge, per print, so
    // every print contributes without a clock being read.
    let mut tracker = LatencyTracker::new();
    tracker.observe_live(server(0), Some(server(700)));
    tracker.observe_live(server(1_000), Some(server(1_020)));
    let s = tracker.sample(1_030, OFFSET_MS).unwrap();
    assert_eq!(s.terminal_lag_ms, Some(20), "the newest print");
    assert_eq!(s.terminal_lag_peak_ms, Some(700), "the worst of the two");
}

#[test]
fn a_blocked_socket_names_quantick_and_a_slow_handover_names_mt5() {
    let mut wire = LatencyTracker::new();
    wire.observe_live(server(0), Some(server(5)));
    let s = wire.sample(4_000, OFFSET_MS).unwrap();
    assert_eq!(s.dominant(), Some(LatencyHop::Transport));
    assert_eq!(s.dominant().unwrap().label(), "chart");

    let mut terminal = LatencyTracker::new();
    terminal.observe_live(server(0), Some(server(4_000)));
    let s = terminal.sample(4_010, OFFSET_MS).unwrap();
    assert_eq!(s.dominant(), Some(LatencyHop::Terminal));
    assert_eq!(s.dominant().unwrap().label(), "MT5");
}

#[test]
fn a_healthy_tape_names_nobody() {
    // Every delay has a larger half. On a four-millisecond tape, saying
    // which one would put a culprit's name on noise — on the chart, and in
    // the diagnostics an agent reads as a finding.
    let mut tracker = LatencyTracker::new();
    tracker.observe_live(server(0), Some(server(2)));
    let s = tracker.sample(4, OFFSET_MS).unwrap();
    assert_eq!(s.arrival_lag_ms, 4);
    assert_eq!(s.dominant(), None);
    assert_eq!(
        s.terminal_lag_ms,
        Some(2),
        "still measured, just not blamed"
    );
}

#[test]
fn a_window_with_no_print_reports_nothing_at_all() {
    // A wedged socket must not be able to keep showing the last healthy
    // split: the readout has to go stale with the tape it describes.
    let mut tracker = LatencyTracker::new();
    assert!(tracker.sample(1_000, OFFSET_MS).is_none());
    tracker.observe_live(server(0), Some(server(1)));
    assert!(tracker.sample(1_000, OFFSET_MS).is_some());
    assert!(
        tracker.sample(9_000, OFFSET_MS).is_none(),
        "the window emptied with the sample"
    );
}

#[test]
fn a_sample_is_due_only_after_a_bounded_number_of_prints() {
    // The bound is what keeps the clock read off the per-print path.
    let mut tracker = LatencyTracker::new();
    for _ in 0..SAMPLE_EVERY_PRINTS - 1 {
        tracker.observe_live(server(0), Some(server(1)));
        assert!(!tracker.due());
    }
    tracker.observe_live(server(0), Some(server(1)));
    assert!(tracker.due());
    tracker.sample(1_000, OFFSET_MS).unwrap();
    assert!(!tracker.due(), "the sample starts a new window");
}

#[test]
fn a_crafted_stamp_cannot_overflow_or_read_backwards() {
    // Any local process can impersonate the bridge on the loopback port, so
    // these two subtractions are the ones a hostile line reaches. Nothing
    // here may panic in debug or wrap in release, and no reading may come
    // out negative — a negative terminal share inflates the transport share
    // and blames quantick for a delay that never happened.
    let mut tracker = LatencyTracker::new();
    tracker.observe_live(0, Some(i64::MIN));
    let s = tracker.sample(1_000, OFFSET_MS).unwrap();
    assert_eq!(s.terminal_lag_ms, Some(0));
    assert!(s.transport_lag_ms.unwrap() >= 0);

    let mut ahead = LatencyTracker::new();
    ahead.observe_live(i64::MIN, Some(i64::MAX));
    let s = ahead.sample(i64::MAX, i64::MIN).unwrap();
    assert!(s.arrival_lag_ms >= 0);
    assert!(s.transport_lag_ms.unwrap() >= 0);

    // The ordinary case, not a hostile one: a bridge stamps a batch once
    // and the terminal hands it a tick during that batch, so the stamp is
    // fractionally older than the tick it carries.
    let mut during = LatencyTracker::new();
    during.observe_live(server(500), Some(server(480)));
    let s = during.sample(600, OFFSET_MS).unwrap();
    assert_eq!(s.terminal_lag_ms, Some(0), "floored, never negative");
    assert_eq!(s.transport_lag_ms, Some(100));
}
