//! The current-book strip pass by pass on a generated book at a live feed's
//! pace, lulls included: a book update every 33 ms, and now and then none
//! for 0.6 to 1.8 s, as a live session's log shows them.
use super::*;
use std::collections::BTreeMap;
use std::io::Write as _;

type Row = (bool, Decimal);
/// Each row's quantity and intensity.
type Rows = BTreeMap<Row, (Decimal, f32)>;

/// The strip's rows, and the lane's newest observed band of each row.
fn strip_and_bands(frame: &VisibleOrderflow) -> (Rows, Rows) {
    let mut strip = Rows::new();
    let mut newest: BTreeMap<Row, (f64, (Decimal, f32))> = BTreeMap::new();
    for cell in frame.projection.cells.iter() {
        let row = (
            matches!(cell.side, crate::history::RestingSide::Bid),
            cell.price_bucket,
        );
        if cell.current_book {
            strip.insert(row, (cell.quantity, cell.intensity));
        } else if !cell.carried && newest.get(&row).is_none_or(|held| cell.x1 >= held.0) {
            newest.insert(row, (cell.x1, (cell.quantity, cell.intensity)));
        }
    }
    let bands = newest
        .into_iter()
        .map(|(row, band)| (row, band.1))
        .collect();
    (strip, bands)
}

/// [`request`] with the lane's clock `idle_ms` past the last book update.
fn request_after(session: &Session, idle_ms: i64, revision: u64) -> ProjectionRequest {
    let mut closed = session.bars.clone();
    let partial = closed.pop();
    native_tape_request(
        (0, revision),
        (closed, partial),
        (session.latest_ms + idle_ms, BAR_MS),
        ((MID - 150) as f64, (MID + 150) as f64),
    )
}

/// The trader's report: the strip keeps blinking and now and then goes dark
/// whole. Counted here: frames with an empty strip, and rows whose colour
/// moved while the band beside them held. The counts go to the test log.
#[test]
fn the_strip_is_never_empty_on_a_feed_with_lulls() {
    let mut previewing = config(false, 120_000);
    previewing.live_lane.forward_book_preview = true;
    let mut session = session_with(3, previewing);
    let lulls_ms = [600_i64, 900, 1_300, 1_800];
    let (mut empty, mut frames, mut changes, mut alone, mut apart, mut readings) =
        (0_u64, 0_u64, 0_u64, 0_u64, 0_u64, 0_u64);
    let mut held: Option<(Rows, Rows)> = None;
    let mut series = String::new();
    for (round, lull_ms) in (0_u64..12).zip(lulls_ms.into_iter().cycle()) {
        // Five seconds of updates, then the lull, the clock running on.
        let steps = (0..150)
            .map(|_| 0_i64)
            .chain((1..=lull_ms / DELTA_MS).map(|step| step * DELTA_MS));
        for (step, idle_ms) in (0_u64..).zip(steps) {
            if idle_ms == 0 {
                session.delta();
            }
            let ask = request_after(&session, idle_ms, round * 1_000 + step);
            let frame = (session.engine.project(&ask, SettledAge::Due)).expect("a frame");
            let (strip, bands) = strip_and_bands(&frame);
            frames += 1;
            empty += u64::from(strip.is_empty());
            for (row, (_, intensity)) in &strip {
                readings += 1;
                apart += u64::from(bands.get(row).is_some_and(|band| band.1 != *intensity));
                let Some((before, before_bands)) = &held else {
                    continue;
                };
                if before.get(row).is_some_and(|was| was.1 != *intensity) {
                    changes += 1;
                    alone += u64::from(before_bands.get(row) == bands.get(row));
                }
            }
            if step % 30 == 0 || (idle_ms > 0 && idle_ms % 330 == 0) {
                let mean = strip.values().map(|row| f64::from(row.1)).sum::<f64>()
                    / strip.len().max(1) as f64;
                series.push_str(&format!(" {idle_ms}:{}:{mean:.3}", strip.len()));
            }
            held = Some((strip, bands));
        }
        session.latest_ms += lull_ms;
    }
    // Straight to the stream: the harness hides what a passing test prints.
    let mut log = std::io::stderr();
    writeln!(
        log,
        "STRIP frames={frames} empty_frames={empty} row_readings={readings} \
         differs_from_band_beside={apart} colour_changes={changes} \
         of_which_band_beside_held={alone} series(idle_ms:rows:mean_intensity)={series}"
    )
    .unwrap();
    assert_eq!(empty, 0, "frames with no strip, of {frames}");
}
