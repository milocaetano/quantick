use std::time::Duration;

use super::{FrameLaps, FrameStage, FrameStageTimings, STAGE_WINDOW_FRAMES};

fn ms(value: u64) -> Duration {
    Duration::from_millis(value)
}

fn frame(timings: &mut FrameStageTimings, laps: &[(FrameStage, u64, Option<usize>)]) {
    let mut frame = FrameLaps::default();
    for &(stage, elapsed, primitives) in laps {
        frame.add(stage, ms(elapsed), primitives);
    }
    timings.absorb(&frame);
    timings.close_frame();
}

#[test]
fn a_stage_run_twice_in_a_frame_is_one_lap_with_both_costs() {
    let mut laps = FrameLaps::default();
    laps.add(FrameStage::Paint, ms(2), Some(10));
    laps.add(FrameStage::Paint, ms(3), Some(5));
    laps.add(FrameStage::Footprint, ms(1), None);
    laps.add(FrameStage::Footprint, ms(1), Some(4));

    let paint = laps.get(FrameStage::Paint).expect("paint ran");
    assert_eq!((paint.elapsed, paint.primitives), (ms(5), Some(15)));
    let footprint = laps.get(FrameStage::Footprint).expect("footprint ran");
    assert_eq!((footprint.elapsed, footprint.primitives), (ms(2), Some(4)));
    assert_eq!(
        laps.get(FrameStage::HeatCells),
        None,
        "a stage never run has no lap"
    );
}

#[test]
fn readings_average_and_worst_the_closed_frames_each_stage_ran_in() {
    let mut timings = FrameStageTimings::default();
    frame(
        &mut timings,
        &[
            (FrameStage::PendingTape, 10, Some(3)),
            (FrameStage::Paint, 4, Some(100)),
        ],
    );
    frame(&mut timings, &[(FrameStage::PendingTape, 30, Some(7))]);
    // Absorbed but not closed: the frame still running is not read.
    let mut open = FrameLaps::default();
    open.add(FrameStage::HeatCells, ms(500), Some(1));
    timings.absorb(&open);

    let readings = timings.readings();
    let stages: Vec<_> = readings.iter().map(|reading| reading.stage).collect();
    assert_eq!(
        stages,
        [FrameStage::PendingTape, FrameStage::Paint],
        "frame order, closed only"
    );
    let pending = readings[0];
    assert_eq!(
        (pending.average, pending.worst, pending.frames),
        (ms(20), ms(30), 2)
    );
    assert_eq!(pending.primitives, Some(7), "the newest frame's primitives");
    assert_eq!((readings[1].average, readings[1].frames), (ms(4), 1));
}

#[test]
fn a_window_keeps_only_its_newest_frames() {
    let mut timings = FrameStageTimings::default();
    frame(&mut timings, &[(FrameStage::Bubbles, 1_000, None)]);
    for _ in 0..STAGE_WINDOW_FRAMES {
        frame(&mut timings, &[(FrameStage::Bubbles, 2, None)]);
    }

    let bubbles = timings.readings()[0];
    assert_eq!(bubbles.frames, STAGE_WINDOW_FRAMES);
    assert_eq!(bubbles.worst, ms(2), "the oldest frame left the window");
}

#[test]
fn every_stage_has_its_own_code() {
    let mut codes: Vec<_> = FrameStage::ALL.iter().map(|stage| stage.code()).collect();
    codes.sort_unstable();
    codes.dedup();
    assert_eq!(codes.len(), FrameStage::ALL.len());
}

/// A frame that drew under half of both neighbours is a blink; a lasting
/// drop, a steady count and a stage drawing a handful are not.
#[test]
fn a_dip_for_one_frame_counts_as_a_blink() {
    let rows = [
        ("one frame gone and back", vec![100, 100, 10, 100, 100], 1),
        ("a lasting drop", vec![100, 100, 10, 10, 10], 0),
        ("steady", vec![100, 90, 110, 100], 0),
        ("a handful flickers by design", vec![6, 1, 6, 1, 6], 0),
        ("two blinks", vec![50, 0, 50, 50, 0, 50], 2),
    ];
    for (row, counts, blinks) in rows {
        let mut timings = FrameStageTimings::default();
        for count in counts {
            frame(
                &mut timings,
                &[(FrameStage::LiquidityEvents, 1, Some(count))],
            );
        }
        let reading = timings.readings()[0];
        assert_eq!(reading.blinks, blinks, "{row}");
    }
}
