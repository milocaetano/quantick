use super::*;

#[test]
fn the_popover_says_where_the_recording_stands() {
    let stopped = RecordStatus::default();
    let recording = RecordStatus {
        recording: true,
        trades: 2,
        file: Some("recorded.csv".into()),
        ..RecordStatus::default()
    };
    let ended = RecordStatus {
        recording: false,
        ..recording.clone()
    };
    let empty = RecordStatus {
        file: None,
        ..ended.clone()
    };
    let failed = RecordStatus {
        error: Some("disk full".to_owned()),
        ..ended.clone()
    };
    // name, status, book feed, reconnecting, saw recording -> tone, sentence, button
    #[rustfmt::skip]
    let rows = [
        ("stopped", &stopped, true, false, false, Tone::Stopped, "order book.", Button::Start),
        ("no book", &stopped, false, false, false, Tone::Stopped, "sends no order book.", Button::Start),
        ("recording", &recording, true, false, true, Tone::Recording, "replay this", Button::Stop),
        ("reconnecting", &recording, true, true, true, Tone::Recording, "continues by itself", Button::Stop),
        ("just stopped", &ended, true, false, true, Tone::Stopped, "is in Replay", Button::OpenReplay),
        ("stopped earlier", &ended, true, false, false, Tone::Stopped, "Save the market", Button::Start),
        ("nothing written", &empty, true, false, true, Tone::Stopped, "Save the market", Button::Start),
        ("error", &failed, true, false, true, Tone::Problem, "disk full", Button::Start),
    ];
    for (name, status, book_feed, reconnecting, saw, tone, sentence, button) in rows {
        let record = Record {
            tab: 7,
            status: status.clone(),
            book_feed,
            reconnecting,
        };
        let face = record.face(saw);
        assert_eq!(record.tone(), tone, "{name}");
        assert!(face.text.contains(sentence), "{name}: {}", face.text);
        assert_eq!(face.button, button, "{name}");
    }
}
