use super::*;

/// The manager reads each state as these words, a suspension with its
/// reason.
#[test]
fn each_status_reads_its_label() {
    assert_eq!(AlertStatus::Monitoring.label(), "Monitoring");
    assert_eq!(AlertStatus::Expired.label(), "Expired");
    let loading = AlertStatus::Suspended(Unavailable::Hydrating);
    assert_eq!(loading.label(), "Suspended: loading history");
    let outside = AlertStatus::Suspended(Unavailable::OutsideTimeDomain);
    assert_eq!(
        outside.label(),
        "Suspended: price is outside the drawing's time range"
    );
    let ended = AlertStatus::Suspended(Unavailable::DrawingEnded);
    assert_eq!(
        ended.label(),
        "Suspended: drawing ends before the current bar; extend it to the right"
    );
}
