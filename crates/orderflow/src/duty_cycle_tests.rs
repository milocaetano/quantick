use super::*;

fn ms(base: Instant, millis: u64) -> Instant {
    base + Duration::from_millis(millis)
}

#[test]
fn a_window_reports_its_stages_and_depth_traffic_once_a_second_passes() {
    let base = Instant::now();
    let mut duty = DutyCycle::default();
    duty.received(ms(base, 0));
    duty.received(ms(base, 100));
    duty.busy(DutyStage::Settled, ms(base, 200), Duration::from_millis(5));
    duty.busy(DutyStage::Live, ms(base, 300), Duration::from_millis(7));
    duty.busy(DutyStage::Live, ms(base, 400), Duration::from_millis(3));
    duty.busy(
        DutyStage::HeldTape,
        ms(base, 500),
        Duration::from_millis(11),
    );
    duty.busy(DutyStage::HeldBook, ms(base, 600), Duration::from_millis(2));
    duty.projected(ms(base, 700));
    assert_eq!(duty.last, None, "a window still open reports nothing");
    duty.received(ms(base, 1_000));
    assert_eq!(
        duty.last,
        Some(DutyReading {
            window_us: 1_000_000,
            settled_us: 5_000,
            live_us: 10_000,
            held_tape_us: 11_000,
            held_book_us: 2_000,
            received: 2,
            projected: 2,
        })
    );
}

#[test]
fn an_update_not_yet_framed_is_projected_in_the_window_that_frames_it() {
    let base = Instant::now();
    let mut duty = DutyCycle::default();
    duty.received(ms(base, 0));
    duty.received(ms(base, 900));
    duty.received(ms(base, 1_100));
    duty.projected(ms(base, 1_200));
    duty.projected(ms(base, 2_100));
    let last = duty.last.expect("the second window closed");
    assert_eq!((last.received, last.projected), (1, 3));
}

#[test]
fn an_idle_worker_keeps_its_last_reading() {
    let base = Instant::now();
    let mut duty = DutyCycle::default();
    duty.received(ms(base, 0));
    duty.received(ms(base, 1_500));
    let kept = duty.last;
    assert_eq!(kept.map(|reading| reading.received), Some(1));
    duty.busy(DutyStage::Live, ms(base, 1_600), Duration::ZERO);
    assert_eq!(duty.last, kept, "nothing closes a window before a second");
}
