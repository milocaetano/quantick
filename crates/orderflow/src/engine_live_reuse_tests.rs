//! The live half continues its sealed tape with the full-depth book drawn.
//!
//! A drawn book used to turn reuse off: every pass re-clustered and
//! re-matched the whole tape window, and every publication renumbered the
//! reductions, so the painter's lineage broke and it reread the tape. These
//! tests play the full-depth session publication by publication and pin that
//! the continued pass is the complete one (cells, reduction ids, evidence,
//! the carried allocation), and that the lineage survives the window sliding.
use super::*;
use crate::projection::{
    LaneFold, LiveMarks, NativeInputs, SealInputs, TapeFacts, TapeReuse, UnbuiltMarks, VolumeDots,
    native_grouping, project_live_folded, project_settled, reusable_through, seal_from_ms,
    seal_tape,
};

/// What one played session observed.
struct Played {
    passes: usize,
    continued: usize,
    lineage_breaks: usize,
    seam_moves: usize,
    matched_cells: usize,
    /// Bands the lane's cap dropped, and current-book rows it kept, over
    /// every pass.
    dropped_cells: usize,
    current_rows: usize,
}

/// Play `publications` worker publications, three deltas apart, on a
/// `window_ms` tape after `minutes` of recording; the settled half is
/// rebuilt every `settled_every` publications, as the worker's cadence does.
/// With `late`, every fifth publication also takes a large print at the
/// touch stamped up to 700 ms behind the newest, so it lands near the seal,
/// behind it or among reductions the seal already split.
fn play(
    minutes: i64,
    window_ms: i64,
    publications: usize,
    settled_every: usize,
    late: bool,
) -> Played {
    play_tuned(
        minutes,
        window_ms,
        publications,
        settled_every,
        late,
        |_| {},
    )
}

/// [`play`] with the print count cap at `max_aggressions`, protecting the
/// live half as the worker does.
fn play_capped(
    minutes: i64,
    window_ms: i64,
    publications: usize,
    settled_every: usize,
    late: bool,
    max_aggressions: usize,
) -> Played {
    play_tuned(
        minutes,
        window_ms,
        publications,
        settled_every,
        late,
        |config| {
            config.max_aggressions = max_aggressions;
        },
    )
}

/// [`play`] on a configuration `tune` adjusts.
fn play_tuned(
    minutes: i64,
    window_ms: i64,
    publications: usize,
    settled_every: usize,
    late: bool,
    tune: impl Fn(&mut HeatmapConfig),
) -> Played {
    let mut config = config(false, window_ms);
    tune(&mut config);
    let capped = config.max_aggressions != HeatmapConfig::default().max_aggressions;
    let mut session = session_with(minutes, config);
    let mut previous: Option<TapeFacts> = None;
    let mut settled = None;
    // The worker's lane fold, kept across publications as the worker keeps it.
    let mut fold = LaneFold::default();
    let mut played = Played {
        passes: 0,
        continued: 0,
        lineage_breaks: 0,
        seam_moves: 0,
        matched_cells: 0,
        dropped_cells: 0,
        current_rows: 0,
    };
    for step in 0..publications {
        for _ in 0..3 {
            session.delta();
        }
        if late && step % 5 == 0 {
            let behind = i64::try_from(step).unwrap() * 37 % 700;
            let trade = Trade {
                agg_id: session.agg_id,
                timestamp_ms: session.latest_ms - behind,
                price: Decimal::from(MID + i64::try_from(step % 2).unwrap() * TICK),
                quantity: Decimal::from(150),
                side: if step % 2 == 0 { Side::Sell } else { Side::Buy },
            };
            session.agg_id += 1;
            session.engine.record_trade(&trade);
        }
        let request = request(&session, 0, session.bars.len(), 1);
        let engine = &session.engine;
        let history = &engine.history;
        let live_edge = engine.live_edge(&request);
        let timeline = BarTimeline::from_bars(
            request.first_bar_index,
            &request.closed,
            request.partial.as_ref(),
            live_edge,
        )
        .with_full_lane_coverage();
        let prices = PriceWindow::from_f64_range(request.price_range).unwrap();
        let zoom = request.dot_zoom.as_ref().unwrap();
        let dots = VolumeDots::resolve(zoom, &request.closed, request.partial.as_ref());
        let seam = timeline.live_boundary_ms();
        let stale = settled
            .as_ref()
            .is_none_or(|settled: &crate::SettledProjection| settled.live_from_ms != seam);
        played.seam_moves += usize::from(stale && settled.is_some());
        if stale || step % settled_every == 0 {
            settled = Some(project_settled(history, &timeline, prices, Some(&dots)));
        }
        let settled = settled.as_ref().unwrap();
        let reuse = previous.as_ref().map(|previous| TapeReuse {
            previous,
            revision: 0,
        });
        // The complete pass: one read of everything, every run placed.
        let complete = project_live_folded(
            history,
            &timeline,
            prices,
            settled,
            Some(&dots),
            None,
            &mut LaneFold::placing_every_run(),
            false,
        );
        let live = project_live_folded(
            history,
            &timeline,
            prices,
            settled,
            Some(&dots),
            reuse,
            &mut fold,
            true,
        );
        // The worker leaves the tape's marks to its cells, keeping only what
        // the frame's readers ask of them.
        let (tape, candles): (Vec<_>, Vec<_>) = complete
            .aggressions
            .iter()
            .cloned()
            .partition(|mark| mark.live);
        let expected = LiveMarks {
            aggressions: candles,
            unbuilt: Some(UnbuiltMarks {
                count: tape.len(),
                price_range: crate::projection::tape_price_range(&tape),
            }),
            ..complete.clone()
        };
        assert_eq!(live, expected, "the live pass at publication {step}");
        let facts = live.tape_facts.as_deref().expect("the tape has facts");
        assert_eq!(
            facts.carry,
            complete.tape_facts.as_deref().unwrap().carry,
            "the carried allocation at publication {step}"
        );
        assert!(
            facts.carry.is_some(),
            "a native pass carries its allocation"
        );
        played.passes += 1;
        played.dropped_cells += live.dropped_cells;
        played.current_rows += live.cells.iter().filter(|cell| cell.current_book).count();
        played.continued += usize::from(reuse.is_some_and(|reuse| {
            let inputs = NativeInputs {
                history,
                timeline: &timeline,
                prices,
                settled,
                dots: &dots,
                coverage: &history.coverage_segments().cloned().collect::<Vec<_>>(),
                live_from_ms: settled.live_from_ms.unwrap(),
                lane_from_ms: timeline.lane_start_ms().unwrap(),
            };
            reusable_through(reuse, &inputs).is_some()
        }));
        played.matched_cells = facts
            .clusters
            .iter()
            .filter(|cell| !cell.liquidity_event_ids.is_empty())
            .count();
        let mut facts = facts.clone();
        seal_tape(
            &mut facts,
            previous.as_ref(),
            SealInputs {
                revision: 0,
                window_ms: dots.tape_window_ms,
                native_width: native_grouping(history.config()).bucket_width,
                seal_from_ms: seal_from_ms(history, &timeline),
                lane_from_ms: timeline.lane_start_ms(),
                recorded: history.counters().aggressions_recorded,
            },
        );
        let kept = previous
            .as_ref()
            .and_then(|previous| previous.seal.as_ref())
            .zip(facts.seal.as_ref())
            .is_some_and(|(before, after)| Arc::ptr_eq(&before.lineage, &after.lineage));
        played.lineage_breaks += usize::from(previous.is_some() && !kept);
        let protect = settled.live_from_ms;
        previous = Some(facts);
        if capped {
            session.engine.history.protect_prints_from(protect);
        }
    }
    played
}

/// Thirty seconds of publications on a fifteen-second tape over the full
/// book: every pass is the complete one, nearly all of them continue the
/// sealed tape, and the lineage breaks only where the seam moved.
#[test]
fn a_drawn_book_continues_the_sealed_tape_exactly() {
    let played = play(2, 15_000, 300, 4, false);
    assert!(
        played.matched_cells > 0,
        "the fixture matches prints with reductions"
    );
    assert!(
        played.continued * 10 >= played.passes * 9,
        "{} of {} passes continued the sealed tape",
        played.continued,
        played.passes
    );
    assert!(
        played.lineage_breaks <= played.seam_moves,
        "{} lineage breaks for {} seam moves",
        played.lineage_breaks,
        played.seam_moves
    );
}

/// Late prints, some behind the seal and some inside the reach of a
/// reduction it split, still build the complete pass: those behind refold,
/// those near it wait for the next seal.
#[test]
fn late_prints_beside_a_drawn_book_build_the_complete_pass() {
    let played = play(2, 15_000, 200, 3, true);
    assert!(
        played.continued > played.passes / 2,
        "{} of {}",
        played.continued,
        played.passes
    );
    assert!(played.continued < played.passes - 1, "a late print refolds");
}

/// A print count cap a busy book outruns inside the window: the worker
/// protects the live half, so the tape still continues, exactly.
#[test]
fn a_count_cap_inside_the_window_still_continues_the_sealed_tape() {
    let played = play_capped(2, 15_000, 200, 4, false, 1_000);
    assert!(
        played.continued * 10 >= played.passes * 9,
        "{} of {} passes continued the sealed tape",
        played.continued,
        played.passes
    );
}

/// The same across a minute, so the seam steps to a new bar mid-play: the
/// pass that follows refolds, and every pass is still the complete one.
#[test]
fn a_drawn_book_refolds_exactly_when_the_seam_moves() {
    let played = play(1, 15_000, 700, 7, false);
    assert!(played.seam_moves > 0, "the play crosses a bar");
    assert!(
        played.continued + played.seam_moves * 2 >= played.passes - 1,
        "{} of {} passes continued across {} seam moves",
        played.continued,
        played.passes,
        played.seam_moves
    );
}

/// A lane past its cell cap, with the book previewed at the edge: the held
/// runs keep, pass after pass, the bands placing every run keeps, in its
/// order, and drop as many.
#[test]
fn a_capped_lane_keeps_what_placing_every_run_keeps() {
    let played = play_tuned(2, 15_000, 200, 4, true, |config| {
        config.max_visible_cells = 150;
        config.live_lane.forward_book_preview = true;
    });
    assert!(played.dropped_cells > 0, "the lane is past its cap");
    assert!(played.current_rows > 0, "the cap keeps current-book rows");
}
