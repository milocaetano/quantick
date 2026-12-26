//! A drawn depth-only reduction holds still while the pane runs live at one
//! zoom: over depth updates, clock slides and settled rebuilds it stays in
//! the frame from its first frame on, only ever moves left with the clock
//! while no bar seals, and keeps its rows.
use std::collections::BTreeMap;

use super::*;
use crate::LiquidityEvidence;
use crate::projection::MarketTransform;

/// Frames played, 16 ms apart: six seconds, six one-second bars sealed.
const FRAMES: usize = 400;
const FRAME_MS: i64 = 16;
/// A depth update this often; the settled half is due this often.
const UPDATE_MS: i64 = 100;
const SETTLED_MS: i64 = 250;
/// Bars on screen beside the tape.
const VISIBLE: i64 = 40;

/// The pane's request at `now_ms`: the [`VISIBLE`] newest short bars, the
/// newest forming, beside the tape, every bar keeping its own index.
fn live_request(session: &Session, now_ms: i64) -> ProjectionRequest {
    let newest = now_ms - now_ms % SHORT_BAR_MS;
    let first = newest - (VISIBLE - 1) * SHORT_BAR_MS;
    let mut closed: Vec<Bar> = (0..VISIBLE)
        .map(|index| short_bar(first + index * SHORT_BAR_MS))
        .collect();
    let partial = closed.pop();
    let mut request = native_tape_request(
        (
            usize::try_from(first / SHORT_BAR_MS).unwrap(),
            u64::try_from(newest / SHORT_BAR_MS).unwrap(),
        ),
        (closed, partial),
        (session.latest_ms, SHORT_BAR_MS),
        ((MID - 150) as f64, (MID + 150) as f64),
    );
    request.lane_now_ms = Some(now_ms);
    request.zoom_slots = usize::try_from(VISIBLE).unwrap() + 64;
    request
}

/// Where a reduction is painted: x in slots across the pane, and its rows.
type Painted = (f64, f64, f64);

#[test]
fn a_drawn_depth_only_reduction_holds_still_through_live_frames() {
    let mut session = session(2, false, 15_000);
    session.engine.view.leaves_tape_marks = true;
    let mut now_ms = session.latest_ms;
    let mut settled_at = now_ms;
    let mut tracks: BTreeMap<(i64, String), Vec<Option<Painted>>> = BTreeMap::new();
    let mut first_bars = Vec::with_capacity(FRAMES);
    for index in 0..FRAMES {
        now_ms += FRAME_MS;
        if session.latest_ms + UPDATE_MS <= now_ms {
            session.latest_ms = now_ms - DELTA_MS;
            session.delta();
        }
        let age = if now_ms - settled_at >= SETTLED_MS {
            settled_at = now_ms;
            SettledAge::Due
        } else {
            SettledAge::Recent
        };
        let ask = live_request(&session, now_ms);
        let frame = session.engine.project(&ask, age).expect("a frame");
        let projection = &frame.projection;
        let map = MarketTransform::on_clock(projection, frame.live_edge, frame.slot_count)
            .carrying_to_now(projection);
        first_bars.push(ask.first_bar_index);
        for event in projection.liquidity_events.iter() {
            if !matches!(event.evidence, LiquidityEvidence::DepthOnly) {
                continue;
            }
            let key = (
                event.timestamp_ms,
                format!("{:?} {}", event.side, event.price_bucket),
            );
            let x = map.point(event.x).map(|x| x * frame.slot_count as f64);
            tracks.entry(key).or_insert_with(|| vec![None; FRAMES])[index] =
                x.map(|x| (x, event.y0, event.y1));
        }
    }
    let (mut blinks, mut backs, mut rows_moved) = (vec![], vec![], vec![]);
    for (key, track) in &tracks {
        let shown: Vec<usize> = (0..FRAMES).filter(|&at| track[at].is_some()).collect();
        for pair in shown.windows(2) {
            let (a, b) = (track[pair[0]].unwrap(), track[pair[1]].unwrap());
            if pair[1] != pair[0] + 1 {
                blinks.push((key, pair[0]));
            }
            // A seal scrolls the bars a slot left: only the clock moves it between.
            let one_view = first_bars[pair[0]] == first_bars[pair[1]];
            if one_view && b.0 > a.0 + 1e-9 {
                backs.push((key, pair[0], a.0, b.0));
            }
            if (a.1, a.2) != (b.1, b.2) {
                rows_moved.push((key, pair[0]));
            }
        }
    }
    assert!(
        tracks.len() > 100,
        "the session drew reductions: {}",
        tracks.len()
    );
    assert_eq!(
        blinks,
        vec![],
        "a drawn reduction left the frame and came back"
    );
    assert_eq!(
        backs,
        vec![],
        "a drawn reduction moved right, against the clock"
    );
    assert_eq!(
        rows_moved,
        vec![],
        "a drawn reduction changed rows at one zoom"
    );
}

/// A mark on the candles stays as it was first drawn there, through the tape
/// leaving its bar and the settled half taking the bar over.
#[test]
fn a_mark_on_the_candles_never_changes() {
    let mut session = session(2, false, 15_000);
    session.engine.view.leaves_tape_marks = true;
    let mut now_ms = session.latest_ms;
    let mut settled_at = now_ms;
    let mut drawn = BTreeMap::new();
    // Every event of the last frame but those a candle hid: one of those showing is late.
    let mut in_frame: Vec<u64> = vec![];
    let (mut changed, mut gone, mut late, mut left_the_tape) = (vec![], vec![], vec![], 0);
    for index in 0..FRAMES {
        now_ms += FRAME_MS;
        if session.latest_ms + UPDATE_MS <= now_ms {
            session.latest_ms = now_ms - DELTA_MS;
            session.delta();
        }
        let age = if now_ms - settled_at >= SETTLED_MS {
            settled_at = now_ms;
            SettledAge::Due
        } else {
            SettledAge::Recent
        };
        let ask = live_request(&session, now_ms);
        let frame = session.engine.project(&ask, age).expect("a frame");
        let projection = &frame.projection;
        let map = MarketTransform::on_clock(projection, frame.live_edge, frame.slot_count)
            .carrying_to_now(projection);
        let tape_x = (frame.slot_count - 1) as f64 / frame.slot_count as f64;
        let mut now = BTreeMap::new();
        let mut hidden = vec![];
        for event in projection.liquidity_events.iter() {
            if map.point(event.x).is_none_or(|x| x >= tape_x - 1e-9) {
                continue;
            }
            left_the_tape += usize::from(event.on_candles != Some(event.evidence));
            if let Some(evidence) = event.on_candles {
                let mark = (evidence, event.timestamp_ms, [event.y0, event.y1]);
                now.insert(event.event_id, mark);
                if index > 0 && !in_frame.contains(&event.event_id) {
                    late.push((index, event.event_id));
                }
            } else {
                hidden.push(event.event_id);
            }
        }
        let on_screen_ms = ask.closed[0].open_time;
        for (id, before) in &drawn {
            let (_, at_ms, _) = *before;
            if at_ms < on_screen_ms {
                continue;
            }
            match now.get(id) {
                Some(after) if after == before => {}
                Some(_) => changed.push((index, *id)),
                None => gone.push((index, *id)),
            }
        }
        drawn = now;
        let events = projection.liquidity_events.iter();
        in_frame = events.map(|event| event.event_id).collect();
        in_frame.retain(|id| !hidden.contains(id));
    }
    let none = (vec![], vec![], vec![]);
    assert_eq!((gone, changed, late), none, "marks gone, changed and late");
    assert!(!drawn.is_empty(), "the candles drew marks");
    assert!(left_the_tape > 0, "a matched mark left the tape");
}
