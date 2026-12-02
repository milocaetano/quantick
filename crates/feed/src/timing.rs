//! Provider-neutral display of stamp timing, without reading any clock.
use crate::FeedLatency;

#[must_use]
pub fn tape_arrival_ms(arrival_ms: Option<i64>, latency: Option<FeedLatency>) -> Option<i64> {
    latency.map(|split| split.arrival_lag_ms).or(arrival_ms)
}
pub use quantick_sources::timing::{STAMP_OFFSET_TOOLTIP, stamp_offset_label};

/// Feed lag beyond this many milliseconds is flagged (exchange → screen).
pub const HIGH_LAG_MS: i64 = 5_000;

/// A tape whose newest event is older than this reads as stale.
///
/// Not the same measurement as [`HIGH_LAG_MS`]: that one is how late a print
/// was when it arrived, an observation that stops ageing once prints stop.
/// This one is wall clock minus the newest event's timestamp, so it is what
/// catches a socket that stays open and delivers nothing — no error, no
/// disconnect, and a healthy-looking arrival figure frozen on screen. Ten
/// seconds is long enough that a quiet minute on a thin instrument does not
/// cry wolf, short enough that a wedged connection is visible.
pub const STALE_TAPE_MS: i64 = 10_000;

/// Replay figures for the provenance section, read from the transport link.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ReplayFigures {
    /// Playback speed multiplier.
    pub speed: f32,
    /// Played fraction in `[0, 1]`.
    pub progress: f32,
}

/// The tape cell: `clock 123 ms` for an unsplit wall-clock difference,
/// `arrival 123 ms` for provider breakdowns, `stale 12 s` / `stale 14 h` when the
/// tape has gone
/// quiet, `10× 45%` while replaying, `arrival —` before the first trade.
///
/// A signed clock difference retains source/local disagreement and is not
/// measured transport delay. Provider breakdowns retain their own provenance.
/// *Staleness* is wall clock minus the newest event's own timestamp, computed
/// every frame. A socket that stays open and delivers nothing keeps a healthy
/// arrival figure forever, so the honest readout is the age of the tape.
///
/// Above [`HIGH_LAG_MS`], the slowest hop replaces `arrival`, for
/// example `MT5 4210 ms`. `LatencyHop::MAX_LABEL_CHARS` keeps it no wider than
/// `arrival`; the hover retains the complete breakdown without widening the row.
#[must_use]
pub fn tape_text(
    replay: Option<ReplayFigures>,
    arrival_ms: Option<i64>,
    tape_age_ms: Option<i64>,
    latency: Option<FeedLatency>,
) -> String {
    if let Some(figures) = replay {
        return format!(
            "{:.0}× {:>3.0}%",
            figures.speed,
            figures.progress.clamp(0.0, 1.0) * 100.0
        );
    }
    live_tape_text(arrival_ms, tape_age_ms, latency, STALE_TAPE_MS, HIGH_LAG_MS)
}

/// A quiet tape reports age; unsplit stamp subtraction reports a signed clock
/// difference. Provider breakdowns may name their own delayed handover hop.
pub fn live_tape_text(
    arrival: Option<i64>,
    age: Option<i64>,
    latency: Option<FeedLatency>,
    stale_ms: i64,
    high_ms: i64,
) -> String {
    if let Some(age) = age.filter(|age| *age > stale_ms) {
        return format!("stale {}", crate::stall::spoken_ms(age));
    }
    let Some(arrival) = tape_arrival_ms(arrival, latency) else {
        return "arrival —".to_owned();
    };
    // The one rule the trade gate also reads: a measured delay, else a clock.
    if latency
        .as_ref()
        .and_then(FeedLatency::measured_ms)
        .is_none()
    {
        return stamp_offset_label(arrival);
    }
    match latency
        .filter(|_| arrival > high_ms)
        .and_then(|split| split.hop)
    {
        Some(hop) => format!("{hop} {arrival} ms"),
        None => format!("arrival {arrival} ms"),
    }
}

/// What the tape cell always says on hover, split or no split.
pub const TAPE_TOOLTIP_BASE: &str = "arrival: the provider's stamp timing breakdown; stale: how long the tape has been silent (a socket can \
     stay open and deliver nothing); replay shows speed and progress instead";

/// The hover text under the tape cell.
///
/// Always explains the two measurements the cell can show, because they are
/// easy to conflate. When the provider has cut its own chain the split follows
/// — the numbers behind the one word on the cell, so a trader who wants to know
/// *how much* of the delay is theirs to fix can read it without leaving the
/// chart.
///
/// Every figure says where it was taken. The feed measures at the socket and
/// the chart measures at the frame, so the two totals are not the same number
/// and must never be printed as though they were; their *difference* is what
/// quantick's own queueing and drawing cost, and that is the one hop neither
/// side can see alone.
#[must_use]
pub fn tape_tooltip(
    arrival_ms: Option<i64>,
    latency: Option<FeedLatency>,
    ms: impl Fn(i64) -> String,
) -> String {
    let mut text = format!("{}\n{}", TAPE_TOOLTIP_BASE, STAMP_OFFSET_TOOLTIP);
    let Some(split) = latency else {
        return text;
    };
    // Both halves or neither: they come from the same pair of stamps, and one
    // alone would invite the reader to infer the other by subtracting from a
    // total that has a different sample behind it.
    if let (Some(source), Some(transport)) = (split.source_lag_ms, split.transport_lag_ms) {
        text.push_str(&format!(
            "\n\nthe feed measured {} from the venue's stamp: {} before it was \
             handed over, {} from there to the socket",
            ms(split.arrival_lag_ms),
            ms(source),
            ms(transport),
        ));
        if let Some(hop) = split.hop {
            text.push_str(&format!(" — most of it in {hop}"));
        }
    }
    if let Some(peak) = split.source_lag_peak_ms {
        text.push_str(&format!(
            "\nslowest handover in the last {} prints: {}",
            split.prints,
            ms(peak),
        ));
    }
    // The hop neither side can see alone. Two measurements taken at two
    // instants, so the difference is an estimate — said out loud rather than
    // presented as a third measured figure.
    if let Some(drawn) = arrival_ms {
        let queued = drawn - split.arrival_lag_ms;
        if queued > 0 {
            text.push_str(&format!(
                "\nthe chart drew it {} after the venue's stamp, so roughly {} \
                 of that was the chart's own queue and drawing",
                ms(drawn),
                ms(queued),
            ));
        }
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn signed_unsplit_offsets_and_real_provider_breakdown_keep_their_meaning() {
        assert_eq!(
            live_tape_text(Some(-920), None, None, 2000, 500),
            "clock -920 ms"
        );
        assert_eq!(
            live_tape_text(Some(920), None, None, 2000, 500),
            "clock 920 ms"
        );
        let split = FeedLatency {
            arrival_lag_ms: 920,
            source_lag_ms: Some(800),
            source_lag_peak_ms: Some(810),
            transport_lag_ms: Some(120),
            hop: Some("terminal"),
            prints: 1,
        };
        assert_eq!(
            live_tape_text(None, None, Some(split), 2000, 500),
            "terminal 920 ms"
        );
        assert_eq!(
            live_tape_text(Some(-920), Some(3000), None, 2000, 500),
            "stale 3 s"
        );
    }

    // The tape cell and its hover, moved here with `tape_text` from the
    // app's status bar; the hover formats as the bar does.
    use quantick_orderflow::format_window_ms;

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
            tape_tooltip(Some(9_000), Some(unsplit), format_window_ms)
                .starts_with(TAPE_TOOLTIP_BASE)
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
}
