use super::*;

#[test]
fn a_paged_history_block_parses_from_its_two_markers() {
    // Verbatim from PROTOCOL.md. The markers bracket ordinary `tick`
    // messages — the block is distinguished by what encloses it, not by a
    // different tick shape, so the mapper stays one code path.
    let BridgeMsg::HistoryStart {
        count_hint,
        opening,
    } = parse_line(r#"{"type":"history_start","count_hint":2000}"#).expect("start parses")
    else {
        panic!("expected history_start");
    };
    assert_eq!(count_hint, Some(2000));
    assert!(
        !opening,
        "the answer to a click is not part of the opening block"
    );

    let BridgeMsg::HistoryEnd {
        exhausted,
        scanned_to_ms,
        remaining,
    } = parse_line(r#"{"type":"history_end","exhausted":true,"scanned_to_ms":1784824200000}"#)
        .expect("end parses")
    else {
        panic!("expected history_end");
    };
    assert!(exhausted, "the bridge said the terminal has nothing older");
    assert_eq!(scanned_to_ms, Some(1_784_824_200_000));
    assert_eq!(
        remaining, None,
        "a click's answer has no successor to count"
    );
}

#[test]
fn an_opening_slice_is_marked_at_both_ends_and_counts_down() {
    // The bridge sends the session in slices behind the block the chart
    // opened on. Both markers carry the flag because only the start says
    // which kind of block this is and only the end can act on it.
    let BridgeMsg::HistoryStart {
        count_hint,
        opening,
    } = parse_line(r#"{"type":"history_start","count_hint":50000,"opening":true}"#)
        .expect("start parses")
    else {
        panic!("expected history_start");
    };
    assert_eq!(count_hint, Some(50_000));
    assert!(opening, "this block answers no request");

    let BridgeMsg::HistoryEnd {
        exhausted,
        remaining,
        ..
    } = parse_line(r#"{"type":"history_end","opening":true,"remaining":29}"#).expect("end parses")
    else {
        panic!("expected history_end");
    };
    assert_eq!(remaining, Some(29), "the chart can say how much is left");
    assert!(
        !exhausted,
        "a slice of the opening block says nothing about the end of the tape"
    );
}

#[test]
fn a_paged_block_that_claims_nothing_is_neither_exhausted_nor_counted() {
    // Both fields are optional, so a bridge that knows neither how many it
    // will send nor whether it reached the end still frames a valid block.
    // The defaults are the cautious ones: no count promised, and the tape
    // is *not* declared finished — retiring the button on a bridge that
    // never said "that is all" would strand history the terminal has.
    let BridgeMsg::HistoryStart {
        count_hint,
        opening,
    } = parse_line(r#"{"type":"history_start"}"#).expect("bare start parses")
    else {
        panic!("expected history_start");
    };
    assert_eq!(count_hint, None);
    assert!(
        !opening,
        "a bridge predating the field means what it always did: a reply, \
             not a slice of the opening session. Defaulting the other way would \
             make an old bridge's page settle nothing and hang the spinner."
    );

    let BridgeMsg::HistoryEnd {
        exhausted,
        scanned_to_ms,
        remaining,
    } = parse_line(r#"{"type":"history_end"}"#).expect("bare end parses")
    else {
        panic!("expected history_end");
    };
    assert_eq!(remaining, None);
    assert!(!exhausted, "absent must not read as 'nothing older exists'");
    assert_eq!(
        scanned_to_ms, None,
        "absent must not read as 'the search reached the epoch'"
    );
}

/// B3 at UTC-3: server time to UTC adds three hours.
const B3_TO_UTC_MS: i64 = 10_800_000;
const SETTLED_DAY: i64 = 20_416 * SERVER_DAY_MS;
const HOUR_MS: i64 = 3_600_000;

/// `fields` read as one settlement line by `readings`, windowed in UTC.
fn read_settlement(readings: &mut SettlementReadings, fields: &str) -> Option<Settlement> {
    let line = format!(r#"{{"type":"settlement"{fields}}}"#);
    match parse_line(&line).expect("a settlement parses") {
        BridgeMsg::Settlement(msg) => readings.read(&msg, |server| server + B3_TO_UTC_MS),
        other => panic!("expected a settlement, got {other:?}"),
    }
}

fn priced(price: &str, at: i64) -> String {
    format!(r#","price":"{price}","time_ms":{at}"#)
}

/// The first reading of a server day, at 10:30, holds from then to the
/// next server midnight, 03:00 UTC; a priceless one withdraws it.
#[test]
fn a_settlement_holds_from_its_reading_to_the_end_of_that_server_day() {
    let day = SETTLED_DAY;
    let mut readings = SettlementReadings::default();
    let at = day + 37_800_000;
    let settled =
        read_settlement(&mut readings, &priced("171750.25", at)).expect("a positive price");
    assert_eq!(settled.price, "171750.25".parse().unwrap());
    assert_eq!(settled.from_ms, at + B3_TO_UTC_MS);
    assert_eq!(settled.until_ms, day + SERVER_DAY_MS + B3_TO_UTC_MS);
    let mut none =
        |fields: &str| read_settlement(&mut readings, &format!(r#"{fields},"time_ms":{at}"#));
    assert_eq!(none(""), None, "the terminal reports none");
    assert_eq!(none(r#","price":"0""#), None);
    assert_eq!(none(r#","price":"n/a""#), None);
    let again = read_settlement(&mut readings, &priced("171750.25", at + HOUR_MS));
    assert_eq!(
        again.map(|again| again.from_ms),
        Some(at + HOUR_MS + B3_TO_UTC_MS),
        "a withdrawal forgets the window held"
    );
}

/// Found by the protocol property: the server day holding `i64::MAX`
/// ends past it, and computing that end overflowed. The window saturates.
#[test]
fn a_settlement_stamped_at_the_end_of_time_saturates_its_window() {
    let mut readings = SettlementReadings::default();
    let mut read = |price: &str| {
        let line = format!(
            r#"{{"type":"settlement","price":"{price}","time_ms":{}}}"#,
            i64::MAX
        );
        let BridgeMsg::Settlement(msg) = parse_line(&line).expect("a settlement parses") else {
            panic!("expected a settlement");
        };
        readings.read(&msg, |server| server)
    };
    let first = read("0.1").expect("a positive price");
    assert_eq!((first.from_ms, first.until_ms), (i64::MAX, i64::MAX));
    let next = read("0.2").expect("a positive price");
    assert_eq!((next.from_ms, next.until_ms), (i64::MAX, i64::MAX));
}

/// WIN on day N reads the N-1 settlement in the morning; B3 publishes
/// day N's at 18:31, after the 18:25 close. The new value holds for the
/// whole next server day, never for the evening of the day it closed, and
/// the next morning's reading of the same value keeps that full day.
#[test]
fn a_value_published_after_the_close_holds_for_the_next_server_day() {
    let day = SETTLED_DAY;
    let utc = |server: i64| server + B3_TO_UTC_MS;
    let mut readings = SettlementReadings::default();
    let morning = day + 9 * HOUR_MS;
    let held = read_settlement(&mut readings, &priced("171750", morning)).unwrap();
    assert_eq!(
        (held.from_ms, held.until_ms),
        (utc(morning), utc(day + SERVER_DAY_MS))
    );
    let published = day + 18 * HOUR_MS + 31 * 60_000;
    let next = read_settlement(&mut readings, &priced("172000", published)).unwrap();
    assert_eq!(next.price, "172000".parse().unwrap());
    assert_eq!(
        (next.from_ms, next.until_ms),
        (utc(day + SERVER_DAY_MS), utc(day + 2 * SERVER_DAY_MS)),
        "the next session's reference, never this evening's"
    );
    let corrected = read_settlement(&mut readings, &priced("172005", published + 1)).unwrap();
    assert_eq!(
        (corrected.from_ms, corrected.until_ms),
        (next.from_ms, next.until_ms)
    );

    let next_morning = day + SERVER_DAY_MS + 9 * HOUR_MS;
    let kept = read_settlement(&mut readings, &priced("172005", next_morning)).unwrap();
    assert_eq!(
        kept, corrected,
        "the next morning's reading does not narrow it"
    );
    let after_close = next_morning + 9 * HOUR_MS + 31 * 60_000;
    let day_after = read_settlement(&mut readings, &priced("172300", after_close)).unwrap();
    assert_eq!(
        day_after.from_ms,
        utc(day + 2 * SERVER_DAY_MS),
        "a change on the day it was read as first is that day's own publication"
    );
}

/// A first reading of a new day at a value nobody vouched for that day
/// holds from the reading, as any first reading does.
#[test]
fn a_new_days_reading_of_another_value_holds_from_the_reading() {
    let day = SETTLED_DAY;
    let mut readings = SettlementReadings::default();
    read_settlement(&mut readings, &priced("171750", day + 9 * HOUR_MS)).unwrap();
    let next_morning = day + SERVER_DAY_MS + 9 * HOUR_MS;
    let fresh = read_settlement(&mut readings, &priced("171760", next_morning)).unwrap();
    assert_eq!(fresh.from_ms, next_morning + B3_TO_UTC_MS);
    assert_eq!(fresh.until_ms, day + 2 * SERVER_DAY_MS + B3_TO_UTC_MS);
}

#[test]
fn a_hello_without_history_paging_does_not_claim_it() {
    // The compatibility case that matters most: every bridge shipped before
    // the back-channel existed. It must still establish a session, and it
    // must not be written to — a bridge that never reads its socket would
    // have the feed's request sit in a receive buffer forever.
    let BridgeMsg::Hello(hello) = parse_line(
        r#"{"type":"hello","schema":1,"bridge":"quantick-mt5-bridge","bridge_version":"0.2.0","symbol":"WIN$N","broker_symbol":"WINQ26","digits":0,"server_utc_offset_s":-10800}"#,
    )
    .expect("a pre-paging hello parses")
    else {
        panic!("expected hello");
    };
    assert_eq!(hello.history_paging, None);

    let BridgeMsg::Hello(pager) = parse_line(
        r#"{"type":"hello","schema":1,"bridge":"quantick-mt5-bridge","bridge_version":"0.3.0","symbol":"WIN$N","broker_symbol":"WINQ26","digits":0,"server_utc_offset_s":-10800,"history_paging":true}"#,
    )
    .expect("a paging hello parses")
    else {
        panic!("expected hello");
    };
    assert_eq!(pager.history_paging, Some(true));
}

#[test]
fn the_load_older_line_is_one_line_and_says_what_it_wants() {
    let line = encode_line(&FeedMsg::LoadOlder {
        count: 2000,
        before_ms: 1_784_824_300_802,
    });
    assert_eq!(
        line, "{\"type\":\"load_older\",\"count\":2000,\"before_ms\":1784824300802}\n",
        "this exact line is what PROTOCOL.md documents and the bridge parses"
    );
    // NDJSON framing: exactly one newline, and it terminates the line. A
    // second one would frame an empty message the bridge has to skip.
    assert_eq!(line.matches('\n').count(), 1);
    assert!(line.ends_with('\n'));
}

#[test]
fn the_back_channel_type_tag_matches_the_python_bridge() {
    // Same treatment as the batch bound below: the wire name lives on both
    // sides, and a rename on one side would look like a bridge that ignores
    // the trader's clicks rather than like a protocol break.
    let bridge = include_str!("../../../plugins/metatrader/bridge/quantick_bridge_core.py");
    let declared = bridge
        .lines()
        .find_map(|line| line.strip_prefix("LOAD_OLDER_TYPE = "))
        .expect("the bridge declares the message type at module level")
        .trim()
        .trim_matches('"');
    let line = encode_line(&FeedMsg::LoadOlder {
        count: 1,
        before_ms: 0,
    });
    assert!(
        line.contains(&format!("\"type\":\"{declared}\"")),
        "the bridge answers `{declared}`; this feed sends {line}"
    );
}

#[test]
fn the_batch_bound_matches_the_python_bridge() {
    // The bound exists on both sides of the wire: Rust drops a session whose
    // line exceeds the cap, and the bridge is what decides how long a line
    // gets. A bridge that drifted upward would take down every session it
    // opened, and the failure would look like a network problem. So the two
    // constants are asserted equal, not assumed — the same treatment the
    // tracked-vs-embedded presets file gets in `bubble_presets.rs`.
    let bridge = include_str!("../../../plugins/metatrader/bridge/quantick_bridge_core.py");
    let declared = bridge
        .lines()
        .find_map(|line| line.strip_prefix("MAX_BARS_PER_RATE_LINE = "))
        .expect("the bridge declares the bound at module level")
        .trim()
        .parse::<usize>()
        .expect("the bound is a plain integer");
    assert_eq!(
        declared, MAX_BARS_PER_RATE_LINE,
        "the bridge batches {declared} candles per line; this decoder is sized for              {MAX_BARS_PER_RATE_LINE}. A line over the cap ends the session it arrives on."
    );
}

#[test]
fn rates_line_stays_under_the_cap() {
    // The bound that keeps a candle block from killing the session it
    // arrives on: a line over MAX_LINE_BYTES is not truncated, it ends the
    // connection. Built here at a width no real instrument reaches — eight
    // integer digits, eight fractional, on all five decimal fields, with a
    // timestamp far past any date a terminal will report.
    let wide = format!("\"{}\"", "9".repeat(8) + "." + &"9".repeat(8));
    let row = format!("[{},{wide},{wide},{wide},{wide},{wide}]", i64::MAX);
    let line = format!(
        "{{\"type\":\"rate\",\"bars\":[{}]}}\n",
        std::iter::repeat_n(row.as_str(), MAX_BARS_PER_RATE_LINE)
            .collect::<Vec<_>>()
            .join(",")
    );
    assert!(
        line.len() < crate::stream::MAX_LINE_BYTES,
        "a full batch must fit the line cap with room to spare: {} bytes of {}",
        line.len(),
        crate::stream::MAX_LINE_BYTES
    );
    // And it really is one line: a newline anywhere inside would reframe
    // the batch into fragments that parse as nothing.
    assert_eq!(line.matches('\n').count(), 1);

    // The shape the size was computed for is the shape that parses.
    let BridgeMsg::Rate(chunk) = parse_line(line.trim_end()).expect("a full batch parses") else {
        panic!("expected a rate batch");
    };
    assert_eq!(chunk.bars.len(), MAX_BARS_PER_RATE_LINE);
}

#[test]
fn a_rates_block_parses_from_its_three_message_types() {
    let BridgeMsg::RatesStart {
        interval_ms,
        count_hint,
    } = parse_line(r#"{"type":"rates_start","interval_ms":60000,"count_hint":43200}"#).unwrap()
    else {
        panic!("expected rates_start");
    };
    assert_eq!(interval_ms, 60_000);
    assert_eq!(count_hint, Some(43_200));

    let BridgeMsg::Rate(chunk) = parse_line(
        r#"{"type":"rate","bars":[[1784824260000,"177790","177850","177780","177800","1234"]]}"#,
    )
    .unwrap() else {
        panic!("expected a rate batch");
    };
    assert_eq!(chunk.bars.len(), 1);
    assert_eq!(chunk.bars[0].0, 1_784_824_260_000);
    assert_eq!(chunk.bars[0].5, "1234");

    // Absent means complete, so a bridge predating the flag still parses.
    assert!(matches!(
        parse_line(r#"{"type":"rates_end"}"#).unwrap(),
        BridgeMsg::RatesEnd { partial: false }
    ));
    assert!(matches!(
        parse_line(r#"{"type":"rates_end","partial":true}"#).unwrap(),
        BridgeMsg::RatesEnd { partial: true }
    ));

    // A count hint is optional, like the backfill's.
    let BridgeMsg::RatesStart { count_hint, .. } =
        parse_line(r#"{"type":"rates_start","interval_ms":60000}"#).unwrap()
    else {
        panic!("expected rates_start");
    };
    assert_eq!(count_hint, None);
}

#[test]
fn a_hello_without_rates_declares_none() {
    // Every bridge that predates candles, and the Expert Advisor, which
    // does not implement them. Absence must read as absence, not as a
    // block that is still coming.
    let line = r#"{"type":"hello","schema":1,"bridge":"b","bridge_version":"0","symbol":"WIN$N","broker_symbol":"WINQ26","digits":0,"server_utc_offset_s":-10800}"#;
    let BridgeMsg::Hello(h) = parse_line(line).unwrap() else {
        panic!("expected hello");
    };
    assert_eq!(h.rates, None);

    let with = line.replace("\"digits\":0", "\"rates\":true,\"digits\":0");
    let BridgeMsg::Hello(h) = parse_line(&with).unwrap() else {
        panic!("expected hello");
    };
    assert_eq!(h.rates, Some(true));
}

#[test]
fn parses_a_real_recorded_hello() {
    // Verbatim first line of tests/fixtures/win_ticks.ndjson (real WIN$N
    // recording, 2026-07-23).
    let line = r#"{"type": "hello", "schema": 1, "bridge": "record_ticks.py", "bridge_version": "0.1.0", "symbol": "WIN$N", "broker_symbol": "WIN$N", "digits": 0, "server_utc_offset_s": -10800}"#;
    let BridgeMsg::Hello(h) = parse_line(line).unwrap() else {
        panic!("expected hello");
    };
    assert_eq!(h.schema, SCHEMA_VERSION);
    assert_eq!(h.symbol, "WIN$N");
    assert_eq!(h.server_utc_offset_s, -10_800);
}

#[test]
fn parses_a_real_recorded_tick() {
    // Verbatim from the same recording: B3 history ticks carry bid/ask "0"
    // and the undocumented 1024 flag bit.
    let line = r#"{"type": "tick", "seq": 1, "time_ms": 1784824300802, "bid": "0", "ask": "0", "last": "177795", "volume": 3, "flags": 1080}"#;
    let BridgeMsg::Tick(t) = parse_line(line).unwrap() else {
        panic!("expected tick");
    };
    assert_eq!(t.seq, 1);
    assert_eq!(t.last, "177795");
    assert_eq!(t.volume, 3);
    assert_eq!(t.flags & flags::LAST, flags::LAST);
}

#[test]
fn hello_depth_fields_are_optional_so_older_bridges_still_connect() {
    // A bridge predating Depth of Market: ticks keep flowing, the book is
    // honestly absent rather than assumed empty.
    let old = r#"{"type": "hello", "schema": 1, "bridge": "b", "bridge_version": "0",
            "symbol": "WIN$N", "broker_symbol": "WINQ26", "digits": 0,
            "server_utc_offset_s": -10800}"#;
    let BridgeMsg::Hello(h) = parse_line(old).unwrap() else {
        panic!("expected hello");
    };
    assert_eq!(h.tick_size, None);
    assert_eq!(h.book_levels, None);

    let with_book = r#"{"type": "hello", "schema": 1, "bridge": "b", "bridge_version": "0",
            "symbol": "WIN$N", "broker_symbol": "WINQ26", "digits": 0,
            "server_utc_offset_s": -10800, "tick_size": "5", "book_levels": 20}"#;
    let BridgeMsg::Hello(h) = parse_line(with_book).unwrap() else {
        panic!("expected hello");
    };
    assert_eq!(h.tick_size.as_deref(), Some("5"));
    assert_eq!(h.book_levels, Some(20));
}

#[test]
fn a_book_image_parses_with_paired_level_arrays() {
    let line = r#"{"type":"book","seq":7,"time_ms":1784824300802,
            "bids":[["177795","3"],["177790","12"]],"asks":[["177800","5"]]}"#;
    let BridgeMsg::Book(book) = parse_line(line).unwrap() else {
        panic!("expected a book image");
    };
    assert_eq!(book.seq, 7);
    assert_eq!(book.time_ms, 1_784_824_300_802);
    assert_eq!(book.bids.len(), 2);
    assert_eq!(book.bids[0], WireLevel("177795".into(), "3".into()));
    assert_eq!(book.asks, vec![WireLevel("177800".into(), "5".into())]);

    // An empty side is legitimate (auction, halted book), not an error.
    let empty = r#"{"type":"book","seq":1,"time_ms":1,"bids":[],"asks":[]}"#;
    let BridgeMsg::Book(book) = parse_line(empty).unwrap() else {
        panic!("expected a book image");
    };
    assert!(book.bids.is_empty() && book.asks.is_empty());
}

#[test]
fn a_tick_carries_the_instant_the_bridge_sent_it() {
    // Verbatim from PROTOCOL.md. `sent_ms` is what makes a late tape
    // diagnosable rather than merely visible: without it the chart can say
    // how late a print was and nothing about which hop spent the time.
    let line = r#"{"type":"tick","seq":1,"time_ms":1784824300802,"sent_ms":1784824300815,"bid":"0","ask":"0","last":"177795","volume":3,"flags":1080}"#;
    let BridgeMsg::Tick(tick) = parse_line(line).unwrap() else {
        panic!("expected a tick");
    };
    assert_eq!(tick.time_ms, 1_784_824_300_802);
    assert_eq!(tick.sent_ms, Some(1_784_824_300_815));
}

#[test]
fn a_bridge_that_predates_the_stamp_still_streams() {
    // Additive within schema 1: the field arrived after bridges were in
    // the wild, and one that never sends it must keep charting. The split
    // is then reported unavailable, never as a zero nobody measured.
    let line = r#"{"type":"tick","seq":1,"time_ms":1784824300802,"bid":"0","ask":"0","last":"177795","volume":3,"flags":1080}"#;
    let BridgeMsg::Tick(tick) = parse_line(line).unwrap() else {
        panic!("expected a tick");
    };
    assert_eq!(tick.sent_ms, None);
    assert_eq!(tick.last, "177795");
}

#[test]
fn heartbeat_offset_is_optional() {
    let with = r#"{"type":"heartbeat","seq_last":42,"time_ms":1,"ticks_sent":42,"server_utc_offset_s":-10800}"#;
    let without = r#"{"type":"heartbeat","seq_last":42,"time_ms":1,"ticks_sent":42}"#;
    let BridgeMsg::Heartbeat(a) = parse_line(with).unwrap() else {
        panic!()
    };
    let BridgeMsg::Heartbeat(b) = parse_line(without).unwrap() else {
        panic!()
    };
    assert_eq!(a.server_utc_offset_s, Some(-10_800));
    assert_eq!(b.server_utc_offset_s, None);
}

#[test]
fn backfill_markers_and_bye_parse() {
    assert!(matches!(
        parse_line(r#"{"type":"backfill_start","count_hint":500}"#).unwrap(),
        BridgeMsg::BackfillStart {
            count_hint: Some(500)
        }
    ));
    assert!(matches!(
        parse_line(r#"{"type":"backfill_start"}"#).unwrap(),
        BridgeMsg::BackfillStart { count_hint: None }
    ));
    assert!(matches!(
        parse_line(r#"{"type":"backfill_end"}"#).unwrap(),
        BridgeMsg::BackfillEnd {}
    ));
    assert!(matches!(
        parse_line(r#"{"type":"bye","reason":"deinit"}"#).unwrap(),
        BridgeMsg::Bye { reason } if reason == "deinit"
    ));
}

#[test]
fn unknown_fields_are_tolerated_unknown_type_is_not() {
    // Forward compatibility: a newer bridge may add fields.
    let extra = r#"{"type":"bye","reason":"x","new_field":123}"#;
    assert!(parse_line(extra).is_ok());
    // But a whole unknown message type is an error, not a silent skip —
    // the *caller* decides to skip (and count) it.
    assert!(parse_line(r#"{"type":"depth","levels":[]}"#).is_err());
    assert!(parse_line("{not json").is_err());
}

#[test]
fn aggressor_flag_decoding_covers_all_cases() {
    assert_eq!(aggressor_from_flags(flags::BUY), AggressorFlag::Buy);
    assert_eq!(aggressor_from_flags(flags::SELL), AggressorFlag::Sell);
    assert_eq!(
        aggressor_from_flags(flags::BUY | flags::SELL),
        AggressorFlag::Ambiguous
    );
    assert_eq!(aggressor_from_flags(0), AggressorFlag::Absent);
    // The real-world 1080 word: LAST|VOLUME|BUY plus undocumented 1024.
    assert_eq!(aggressor_from_flags(1080), AggressorFlag::Buy);
}
