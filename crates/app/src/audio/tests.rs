use super::*;

/// The port's other implementation records what it was asked for, in
/// order — the whole reason the alarm can be tested at all.
#[test]
fn the_recording_sink_keeps_what_it_was_asked_to_play() {
    let sink = RecordingAlerts::default();
    // The handle the test keeps and the one the app is given are the
    // same recorder — the whole point of sharing it.
    let mut installed = sink.clone();
    let first = Cue::whole(AlertSound::Critical);
    let second = Cue::cut_after(AlertSound::Beep, 3);
    installed.warm_up(first);
    assert_eq!(installed.play(&[first]), Ok(()));
    assert_eq!(installed.play(&[second]), Ok(()));
    assert_eq!(sink.cues(), vec![first, second]);
    assert_eq!(sink.sounds(), vec![AlertSound::Critical, AlertSound::Beep]);
    assert_eq!(sink.warmed_up(), vec![first]);
}
