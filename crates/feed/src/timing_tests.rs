//! The tape cell and its hover, moved here with `tape_text` from the app's
//! status bar; the hover formats as the bar does.

use super::*;
use quantick_orderflow_core::lane_window::format_window_ms;

#[test]
fn lag_cell_reports_replay_live_and_waiting() {
    let replay = Some(ReplayFigures {
        speed: 10.0,
        progress: 0.45,
    });
    assert_eq!(tape_text(replay, None, None, None), "10×  45%");
    assert_eq!(tape_text(None, Some(230), Some(300), None), "clock 230 ms");
    // The tape has gone quiet: the stored arrival figure is stale itself.
    assert_eq!(
        tape_text(None, Some(42), Some(12_000), None),
        "stale 12 s",
        "a wedged socket keeps a healthy-looking arrival forever"
    );
    // A chart opened before the open, on the session that closed the
    // afternoon before. This cell is the always-visible half of how old
    // the tape is; the corner is the other half.
    assert_eq!(
        tape_text(None, Some(42), Some(14 * 3_600_000), None),
        "stale 14 h",
        "an overnight close is not fifty thousand seconds"
    );
    assert_eq!(tape_text(None, None, None, None), "arrival —");
}

/// A split as a bridge reports one.
fn split(arrival: i64, source: i64, transport: i64, hop: &'static str) -> FeedLatency {
    FeedLatency {
        arrival_lag_ms: arrival,
        source_lag_ms: Some(source),
        source_lag_peak_ms: Some(source + 100),
        transport_lag_ms: Some(transport),
        hop: Some(hop),
        prints: 64,
    }
}

#[test]
fn a_late_tape_names_the_hop_and_a_healthy_one_stays_quiet() {
    // One word is what a trader mid-session can act on: look at the
    // terminal, or look at the chart. It appears only when there is
    // something to act on — a cell that always carries a second word stops
    // being read, and a healthy tape naming its nominally slowest hop is
    // noise dressed as a diagnosis.
    let late = split(9_000, 8_800, 200, "MT5");
    assert_eq!(
        tape_text(None, Some(9_600), Some(9_000), Some(late)),
        "MT5 9000 ms"
    );
    let healthy = split(120, 90, 30, "MT5");
    assert_eq!(
        tape_text(None, Some(140), Some(120), Some(healthy)),
        "arrival 120 ms"
    );
}

#[test]
fn the_cell_shows_the_total_its_own_halves_add_up_to() {
    // The regression this shape exists to prevent: the cell showing the
    // chart's end-to-end figure while the hover broke down the feed's, so
    // the trader read a total that its own halves did not sum to. The
    // chart's figure is larger — it also counts the queue and the frame —
    // and the hover is where it is named, as its own measurement.
    let late = split(9_000, 8_800, 200, "MT5");
    assert_eq!(tape_arrival_ms(Some(9_600), Some(late)), Some(9_000));
    assert_eq!(
        late.source_lag_ms.unwrap() + late.transport_lag_ms.unwrap(),
        late.arrival_lag_ms
    );
    // A provider with no split to publish is untouched: the chart's own
    // figure is the only one there is.
    assert_eq!(tape_arrival_ms(Some(120), None), Some(120));
}

#[test]
fn naming_the_hop_never_widens_the_cell() {
    // The three sections of this row share one width with no budget between
    // them, so a cell that grows pushes the machinery readouts off the end.
    // Measured at 1000 px: appending the hop overlapped `bars`/`trades`
    // outright, and swapping in an eight-character name still grazed them.
    // `LatencyHop::MAX_LABEL_CHARS` is therefore the width of `arrival`
    // itself; this is the other half of that bargain, asserted where the
    // cell is built, and it is `<=` with no slack on purpose.
    let plain = tape_text(None, Some(18_112), Some(100), None);
    for hop in quantick_feed_mt5::LatencyHop::ALL.map(quantick_feed_mt5::LatencyHop::label) {
        let named = tape_text(
            None,
            Some(18_112),
            Some(100),
            Some(split(18_112, 17_980, 132, hop)),
        );
        assert!(
            named.chars().count() <= plain.chars().count(),
            "{named:?} is wider than {plain:?}"
        );
    }
}

#[test]
fn a_stale_tape_still_reports_staleness_over_any_split() {
    // A wedged socket is the one state where the arrival figure lies, and
    // a hop name beside it would make the lie more convincing.
    assert_eq!(
        tape_text(
            None,
            Some(9_000),
            Some(60_000),
            Some(split(9_000, 8_800, 200, "MT5"))
        ),
        "stale 60 s"
    );
}

#[test]
fn the_hover_says_where_each_figure_was_taken() {
    // The feed measures at the socket and the chart at the frame, so the
    // two totals are different numbers about different things. Printing
    // them as one is what produced three figures that did not reconcile;
    // naming the gap turns it into the one hop neither side sees alone.
    let text = tape_tooltip(
        Some(9_600),
        Some(split(9_000, 8_800, 200, "MT5")),
        format_window_ms,
    );
    assert!(text.starts_with(TAPE_TOOLTIP_BASE), "the base always leads");
    assert!(text.contains("the feed measured 9 s from the venue's stamp"));
    assert!(text.contains("8 s before it was handed over"));
    assert!(text.contains("200 ms from there to the socket"));
    assert!(text.contains("most of it in MT5"));
    assert!(text.contains("slowest handover in the last 64 prints"));
    assert!(
        text.contains("the chart's own queue and drawing"),
        "the hop neither side can see alone is named: {text}"
    );
}

#[test]
fn a_provider_that_cannot_split_says_only_what_it_measured() {
    // Data honesty: no invented zeros, and no breakdown of a chain nobody
    // cut. The hover is exactly what it always was.
    assert!(tape_tooltip(Some(120), None, format_window_ms).starts_with(TAPE_TOOLTIP_BASE));
    let unsplit = FeedLatency {
        arrival_lag_ms: 9_000,
        source_lag_ms: None,
        source_lag_peak_ms: None,
        transport_lag_ms: None,
        hop: None,
        prints: 3,
    };
    assert!(
        tape_tooltip(Some(9_000), Some(unsplit), format_window_ms).starts_with(TAPE_TOOLTIP_BASE)
    );
    assert_eq!(
        tape_text(None, Some(9_000), Some(9_000), Some(unsplit)),
        "clock 9000 ms"
    );
}

#[test]
fn replay_progress_is_clamped_to_a_percentage() {
    let over = Some(ReplayFigures {
        speed: 1.0,
        progress: 1.7,
    });
    assert_eq!(tape_text(over, None, None, None), "1× 100%");
}
