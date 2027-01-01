use super::*;

fn dec(text: &str) -> Decimal {
    Decimal::from_str(text).unwrap()
}

const SAMPLE: &str = "\
# quantick-replay 1
# symbol=WINJ26
# timezone=-03:00
# side_source=bid_ask
Date,Time,Price,Bid,Ask,Volume,Side
2026-03-16,10:01:08.000,182035,182030,182035,12,B
2026-03-16,10:01:09.250,182025,182025,182030,4,S
";

#[test]
fn reads_metadata_and_columns() {
    let header = parse_header(SAMPLE).unwrap();
    assert_eq!(header.version, Some(1));
    assert_eq!(header.symbol.as_deref(), Some("WINJ26"));
    assert_eq!(header.timezone, UtcOffset::from_minutes(-180).unwrap());
    assert!(header.timezone_declared);
    assert_eq!(header.side_source.as_deref(), Some("bid_ask"));
    assert_eq!(header.header_line, 5);
    assert!(header.columns.has_quotes());
}

#[test]
fn a_byte_order_mark_does_not_hide_the_first_line() {
    // A recording saved by PowerShell, Excel or most Windows editors opens
    // with a BOM. Rejecting it would fail the file for a missing `Date`
    // column it plainly has — the most baffling possible rejection.
    let with_bom = format!("\u{feff}{SAMPLE}");
    let header = parse_header(&with_bom).expect("the BOM is invisible, not fatal");
    assert_eq!(header.symbol.as_deref(), Some("WINJ26"));

    let parsed = parse_file(&with_bom, ParseOptions::default()).unwrap();
    assert!(!parsed.trades.is_empty());
}

#[test]
fn parses_trades_into_utc_epoch_millis() {
    let parsed = parse_file(SAMPLE, ParseOptions::default()).unwrap();
    assert_eq!(parsed.trades.len(), 2);
    // 2026-03-16 10:01:08 at UTC-03:00 is 13:01:08 UTC.
    let civil = civil_parts(parsed.trades[0].timestamp_ms, UtcOffset::UTC);
    assert_eq!(civil.date_field(), "2026-03-16");
    assert_eq!(civil.time_field(), "13:01:08.000");
    assert_eq!(parsed.trades[0].price, dec("182035"));
    assert_eq!(parsed.trades[0].quantity, dec("12"));
    assert_eq!(parsed.trades[0].side, Side::Buy);
    assert_eq!(parsed.trades[1].side, Side::Sell);
    assert_eq!(
        parsed.trades[1].timestamp_ms - parsed.trades[0].timestamp_ms,
        1250
    );
    // Synthetic ids number the prints in file order.
    assert_eq!(parsed.trades[0].agg_id, 1);
    assert_eq!(parsed.trades[1].agg_id, 2);
    assert!(parsed.quotes.is_empty(), "quotes are opt-in");
}

#[test]
fn collects_quotes_when_asked() {
    let parsed = parse_file(SAMPLE, ParseOptions { keep_quotes: true }).unwrap();
    assert_eq!(parsed.quotes.len(), 2);
    assert_eq!(parsed.quotes[0].bid, dec("182030"));
    assert_eq!(parsed.quotes[0].ask, dec("182035"));
}

#[test]
fn column_order_is_free_and_extra_columns_are_ignored() {
    let text = "\
Side,Volume,Time,Date,Exchange,Price
B,7,09:00:00,2026-03-16,BVMF,182000
";
    let parsed = parse_file(text, ParseOptions::default()).unwrap();
    assert_eq!(parsed.trades[0].quantity, dec("7"));
    assert_eq!(parsed.trades[0].price, dec("182000"));
    assert_eq!(parsed.header.columns.ignored(), ["Exchange"]);
    assert!(!parsed.header.columns.has_quotes());
}

#[test]
fn an_id_column_replaces_the_synthetic_sequence() {
    let text = "\
Id,Date,Time,Price,Volume,Side
9001,2026-03-16,09:00:00,100,1,B
9002,2026-03-16,09:00:01,101,1,S
";
    let parsed = parse_file(text, ParseOptions::default()).unwrap();
    assert_eq!(parsed.trades[0].agg_id, 9001);
    assert_eq!(parsed.trades[1].agg_id, 9002);
}

#[test]
fn no_timezone_line_means_utc_and_says_so() {
    let text = "Date,Time,Price,Volume,Side\n2026-03-16,00:00:00,1,1,B\n";
    let parsed = parse_file(text, ParseOptions::default()).unwrap();
    assert_eq!(parsed.header.timezone, UtcOffset::UTC);
    assert!(!parsed.header.timezone_declared);
    assert_eq!(parsed.trades[0].timestamp_ms, 1_773_619_200_000);
}

#[test]
fn missing_required_column_names_it() {
    let err = parse_file("Date,Time,Price,Volume\n", ParseOptions::default()).unwrap_err();
    assert_eq!(err.kind, FormatErrorKind::MissingColumn);
    assert!(err.detail.contains("Side"), "{}", err.detail);
    assert!(err.advice().contains("Side"));
}

#[test]
fn a_semicolon_export_is_told_what_is_wrong_with_it() {
    for text in [
        "Date;Time;Price;Volume;Side\n2026-03-16;10:00:00;1;1;B\n",
        "Date\tTime\tPrice\tVolume\tSide\n2026-03-16\t10:00:00\t1\t1\tB\n",
    ] {
        let err = parse_file(text, ParseOptions::default()).unwrap_err();
        assert_eq!(err.kind, FormatErrorKind::MissingColumn);
        assert!(
            err.detail.contains("not a comma"),
            "should name the separator, said: {}",
            err.detail
        );
    }
}

#[test]
fn a_file_without_a_header_is_rejected() {
    let err = parse_file("# only comments\n\n", ParseOptions::default()).unwrap_err();
    assert_eq!(err.kind, FormatErrorKind::MissingHeader);
    assert_eq!(err.line, 0);
}

#[test]
fn a_header_without_rows_is_rejected() {
    let err = parse_file(CANONICAL_HEADER, ParseOptions::default()).unwrap_err();
    assert_eq!(err.kind, FormatErrorKind::Empty);
}

#[test]
fn duplicate_columns_are_rejected() {
    let err = parse_file(
        "Date,Time,Price,Price,Volume,Side\n",
        ParseOptions::default(),
    )
    .unwrap_err();
    assert_eq!(err.kind, FormatErrorKind::DuplicateColumn);
}

#[test]
fn short_rows_report_the_line() {
    let text = "Date,Time,Price,Volume,Side\n2026-03-16,09:00:00,100,1,B\n2026-03-16,09:00:01\n";
    let err = parse_file(text, ParseOptions::default()).unwrap_err();
    assert_eq!(err.kind, FormatErrorKind::FieldCount);
    assert_eq!(err.line, 3);
}

#[test]
fn impossible_dates_are_rejected() {
    for date in [
        "2026-02-29",
        "1900-02-29",
        "2026-02-30",
        "2026-00-01",
        "2026-13-01",
        "2026-08-00",
        "2026-08-32",
        "16/03/2026",
        "2026-3-16",
    ] {
        let text = format!("Date,Time,Price,Volume,Side\n{date},09:00:00,1,1,B\n");
        let err = parse_file(&text, ParseOptions::default()).unwrap_err();
        assert_eq!(err.kind, FormatErrorKind::Date, "{date}");
    }
    // A real leap day still loads.
    for date in ["2028-02-29", "2000-02-29"] {
        let text = format!("Date,Time,Price,Volume,Side\n{date},09:00:00,1,1,B\n");
        assert!(parse_file(&text, ParseOptions::default()).is_ok(), "{date}");
    }
}

#[test]
fn malformed_times_are_rejected() {
    for time in ["9:00:00", "09:00", "09:00:61", "24:00:00", "09:00:00."] {
        let text = format!("Date,Time,Price,Volume,Side\n2026-03-16,{time},1,1,B\n");
        let err = parse_file(&text, ParseOptions::default()).unwrap_err();
        assert_eq!(err.kind, FormatErrorKind::Time, "{time}");
    }
}

#[test]
fn sub_millisecond_precision_truncates() {
    let text = "Date,Time,Price,Volume,Side\n2026-03-16,09:00:00.123456,1,1,B\n";
    let parsed = parse_file(text, ParseOptions::default()).unwrap();
    let civil = civil_parts(parsed.trades[0].timestamp_ms, UtcOffset::UTC);
    assert_eq!(civil.milli, 123);
}

#[test]
fn ambiguous_side_tokens_are_refused_by_name() {
    let text = "Date,Time,Price,Volume,Side\n2026-03-16,09:00:00,1,1,A\n";
    let err = parse_file(text, ParseOptions::default()).unwrap_err();
    assert_eq!(err.kind, FormatErrorKind::Side);
    assert!(err.detail.contains("ambiguous"), "{}", err.detail);
}

#[test]
fn rows_must_move_forward_in_time() {
    let text = "\
Date,Time,Price,Volume,Side
2026-03-16,09:00:01,1,1,B
2026-03-16,09:00:00,1,1,B
";
    let err = parse_file(text, ParseOptions::default()).unwrap_err();
    assert_eq!(err.kind, FormatErrorKind::OutOfOrder);
    assert_eq!(err.line, 3);
    // Equal timestamps are normal — several prints share a millisecond.
    let same = "\
Date,Time,Price,Volume,Side
2026-03-16,09:00:01,1,1,B
2026-03-16,09:00:01,1,1,S
";
    assert!(parse_file(same, ParseOptions::default()).is_ok());
}

#[test]
fn a_bad_timezone_line_is_an_error_not_a_guess() {
    let text = "# timezone=Brazil/East\nDate,Time,Price,Volume,Side\n2026-03-16,09:00:00,1,1,B\n";
    let err = parse_file(text, ParseOptions::default()).unwrap_err();
    assert_eq!(err.kind, FormatErrorKind::Timezone);
    assert_eq!(err.line, 1);
}

#[test]
fn utc_offsets_parse_in_every_common_spelling() {
    assert_eq!(UtcOffset::parse("UTC"), Some(UtcOffset::UTC));
    assert_eq!(UtcOffset::parse("Z"), Some(UtcOffset::UTC));
    assert_eq!(UtcOffset::parse("-03:00").unwrap().minutes(), -180);
    assert_eq!(UtcOffset::parse("-0300").unwrap().minutes(), -180);
    assert_eq!(UtcOffset::parse("-3").unwrap().minutes(), -180);
    assert_eq!(UtcOffset::parse("+05:30").unwrap().minutes(), 330);
    assert_eq!(UtcOffset::parse("+05:30").unwrap().label(), "+05:30");
    assert_eq!(UtcOffset::parse("nonsense"), None);
    assert_eq!(UtcOffset::parse("-03:99"), None);
}

#[test]
fn written_files_round_trip() {
    let header = WriteHeader {
        symbol: "WINJ26".to_string(),
        timezone: UtcOffset::parse("-03:00").unwrap(),
        side_source: "bid_ask".to_string(),
        source: Some("mt5_orderflow_20260316.ndjson".to_string()),
    };
    let trades = vec![
        Trade {
            agg_id: 1,
            timestamp_ms: 1_773_666_068_000,
            price: dec("182035"),
            quantity: dec("12"),
            side: Side::Buy,
        },
        Trade {
            agg_id: 2,
            timestamp_ms: 1_773_666_069_250,
            price: dec("182025"),
            quantity: dec("4"),
            side: Side::Sell,
        },
    ];
    let quotes = [
        Quote {
            bid: dec("182030"),
            ask: dec("182035"),
        },
        Quote {
            bid: dec("182025"),
            ask: dec("182030"),
        },
    ];

    let mut text = write_header(&header);
    for (trade, quote) in trades.iter().zip(quotes) {
        write_trade(&mut text, trade, Some(quote), header.timezone);
    }

    let parsed = parse_file(&text, ParseOptions { keep_quotes: true }).unwrap();
    assert_eq!(parsed.trades, trades);
    assert_eq!(parsed.quotes, quotes);
    assert_eq!(parsed.header.symbol.as_deref(), Some("WINJ26"));
    assert_eq!(parsed.header.timezone, header.timezone);
    assert_eq!(parsed.header.side_source.as_deref(), Some("bid_ask"));
}

#[test]
fn missing_quotes_are_written_empty_not_zero() {
    let mut text = String::new();
    write_trade(
        &mut text,
        &Trade {
            agg_id: 1,
            timestamp_ms: 0,
            price: dec("1"),
            quantity: dec("1"),
            side: Side::Buy,
        },
        None,
        UtcOffset::UTC,
    );
    assert_eq!(text, "1970-01-01,00:00:00.000,1,,,1,B\n");
}

#[test]
fn epoch_millis_is_the_inverse_of_civil_parts() {
    let offset = UtcOffset::parse("-03:00").unwrap();
    let civil = CivilTime {
        year: 2026,
        month: 3,
        day: 16,
        hour: 10,
        minute: 1,
        second: 8,
        milli: 250,
    };
    let ms = civil.epoch_millis(offset);
    assert_eq!(civil_parts(ms, offset), civil);
    // Same instant, read in UTC, is three hours later on the clock.
    assert_eq!(civil_parts(ms, UtcOffset::UTC).time_field(), "13:01:08.250");
    // And it agrees with what the row parser produces.
    let text = "# timezone=-03:00\nDate,Time,Price,Volume,Side\n2026-03-16,10:01:08.250,1,1,B\n";
    let parsed = parse_file(text, ParseOptions::default()).unwrap();
    assert_eq!(parsed.trades[0].timestamp_ms, ms);
}

#[test]
fn gap_lines_say_which_stretches_are_missing_or_that_none_is() {
    let rows: [(&str, Option<&[(i64, i64)]>); 4] = [
        ("", None),
        ("# gap=\n", Some(&[])),
        ("# gap=50,60\n# gap=10, 20\n", Some(&[(10, 20), (50, 60)])),
        ("# gap=\n# gap=10,20\n", Some(&[(10, 20)])),
    ];
    for (lines, expected) in rows {
        let header = parse_header(&format!("{lines}{CANONICAL_HEADER}\n")).expect(lines);
        assert_eq!(header.gaps.as_deref(), expected, "{lines:?}");
    }
    for bad in ["# gap=10\n", "# gap=20,10\n", "# gap=a,b\n"] {
        let refused = parse_header(&format!("{bad}{CANONICAL_HEADER}\n"));
        assert_eq!(
            refused.map_err(|e| e.kind),
            Err(FormatErrorKind::Gap),
            "{bad:?}"
        );
    }
}
