use super::*;

#[test]
fn a_line_is_placed_by_what_it_may_have_cost() {
    let cases: [(&str, &[u8], Lost); 12] = [
        ("trade", br#"{"type":"trade","symbol":"W"}"#, Lost::Tape),
        (
            "batch",
            br#"{"type":"trades_batch","trades":1}"#,
            Lost::Tape,
        ),
        ("gap", br#"{"type":"tape_gap"}"#, Lost::Tape),
        ("book", br#"{"type":"book_delta"}"#, Lost::Book),
        ("candles", br#"{"type":"ohlcv_history"}"#, Lost::Candles),
        ("older", br#"{"type":"history_prepended"}"#, Lost::OlderPage),
        (
            "notice",
            br#"{"type":"notice","level":"new"}"#,
            Lost::Nothing,
        ),
        ("unit-less", br#"{"type":"order_report"}"#, Lost::Nothing),
        ("new type", br#"{"type":"greeks_v2"}"#, Lost::Unknown),
        ("no type", br#"{"symbol":"W"}"#, Lost::Anything),
        ("cut short", br#"{"type":"trade","sym"#, Lost::Anything),
        ("not utf-8", b"{\"type\":\"trade\xff\"}", Lost::Anything),
    ];
    for (name, line, lost) in cases {
        assert_eq!(Unread::of(line).lost, lost, "{name}");
    }
}

#[test]
fn only_a_word_is_kept_as_a_type() {
    let said = Unread::of(br#"{"type":"login 12345","symbol":"W","request_id":7}"#);
    assert_eq!(said.kind, None);
    assert_eq!(said.symbol.as_deref(), Some("W"));
    assert_eq!(said.request_id, Some(7));
}

#[test]
fn broken_lines_in_a_row_end_the_session_and_a_readable_one_starts_over() {
    let mut health = Health::default();
    for _ in 1..BROKEN_LIMIT {
        assert_eq!(health.dropped(Lost::Tape), None);
    }
    health.read();
    for _ in 1..BROKEN_LIMIT {
        assert_eq!(health.dropped(Lost::Anything), None);
    }
    assert_eq!(health.dropped(Lost::Unknown), None);
    assert!(health.dropped(Lost::Nothing).is_some());
}

#[test]
fn silence_ends_the_session_and_one_readable_line_is_life() {
    let mut health = Health::default();
    for _ in 0..QUIET_PINGS * OPENING {
        assert_eq!(health.pinged(), None, "while it starts");
    }
    assert!(health.pinged().is_some_and(|why| why.contains("90 s")));

    health.read();
    for _ in 0..3 {
        for _ in 0..QUIET_PINGS {
            assert_eq!(health.pinged(), None, "a quiet market");
        }
        health.read();
    }
    for _ in 0..QUIET_PINGS {
        assert_eq!(health.pinged(), None);
    }
    assert!(health.pinged().is_some_and(|why| why.contains("30 s")));
}
