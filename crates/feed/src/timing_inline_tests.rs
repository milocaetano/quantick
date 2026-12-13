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
