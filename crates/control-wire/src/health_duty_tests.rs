use super::*;
use quantick_orderflow::duty_cycle::DutyReading;

#[test]
fn a_window_reads_as_milliseconds_and_updates_per_second() {
    let reading = DutyReading {
        window_us: 2_000_000,
        settled_us: 40_000,
        live_us: 500_000,
        held_tape_us: 60_000,
        held_book_us: 10_000,
        received: 90,
        projected: 30,
    };
    let duty = WorkerDutySnapshot::new(&reading).expect("a closed window");
    let text = |value: &CanonicalDecimal| value.as_str().to_owned();
    assert_eq!(
        [
            text(&duty.window_ms),
            text(&duty.settled_busy_ms_per_s),
            text(&duty.live_busy_ms_per_s),
            text(&duty.held_tape_busy_ms_per_s),
            text(&duty.held_book_busy_ms_per_s),
            text(&duty.depth_updates_received_per_s),
            text(&duty.depth_updates_projected_per_s),
        ],
        ["2000", "20", "250", "30", "5", "45", "15"]
    );
}

#[test]
fn a_zero_length_window_reports_nothing() {
    assert_eq!(WorkerDutySnapshot::new(&DutyReading::default()), None);
}

#[test]
fn a_merged_tape_reads_its_column_and_an_exact_one_nothing() {
    let read = |tape_heat_column_ms| {
        let mut rebuilds = RebuildRecord::default();
        rebuilds.tape_heat_column_ms = tape_heat_column_ms;
        let wire = serde_json::to_value(FlowDiagnosisSnapshot::new(&[], &rebuilds)).unwrap();
        wire.get("tape_heat_column_ms").cloned()
    };
    assert_eq!(read(Some(3_750)), Some(3_750.into()));
    assert_eq!(read(None), None);
}
