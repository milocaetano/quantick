use super::*;

/// A pinned clock is what this thread reads, and releasing it reads the
/// real one again: the frame tests' settled time rests on both.
#[test]
fn a_pinned_wall_clock_is_read_until_released() {
    pin_wall_clock(Some(42));
    assert_eq!(wall_clock_ms(), 42);
    assert_eq!(test_now().wall_ms, 42);
    pin_wall_clock(None);
    assert!(wall_clock_ms() > 42);
}

/// Each mark laps the time since the one before under the stage that ended,
/// so consecutive stages never share a moment.
#[test]
fn a_stage_clock_laps_each_stage_since_the_previous_mark() {
    use quantick_orderflow::frame_stages::FrameStage;
    let mut clock = StageClock::start();
    std::thread::sleep(std::time::Duration::from_millis(5));
    clock.ended(FrameStage::HeatCells, Some(3));
    clock.ended(FrameStage::Paint, None);

    let heat = clock
        .laps()
        .get(FrameStage::HeatCells)
        .expect("heat lapped");
    let paint = clock.laps().get(FrameStage::Paint).expect("paint lapped");
    assert!(
        heat.elapsed >= std::time::Duration::from_millis(5),
        "{heat:?}"
    );
    assert!(
        paint.elapsed < heat.elapsed,
        "paint starts where heat ended"
    );
    assert_eq!((heat.primitives, paint.primitives), (Some(3), None));
}
