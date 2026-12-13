use super::*;

fn sample(side: Side, pnl: i64, reason: ExitReason) -> ClosedTrade {
    ClosedTrade {
        pnl_points: Decimal::from(pnl),
        exit_reason: reason,
        entry_agg_id: Some(41),
        exit_agg_id: Some(57),
        mae_points: Some(Decimal::new(15, 1)),
        mfe_points: Some(Decimal::from(6)),
        ..ClosedTrade::new(
            side,
            Decimal::from(2),
            Decimal::new(10050, 2),
            Decimal::new(10325, 2),
            1_700_000_000_000,
            1_700_000_060_000,
        )
    }
}

#[test]
fn write_then_parse_round_trips_exactly() {
    let mut paid = sample(Side::Sell, -3, ExitReason::StopLoss);
    paid.fees_points = Decimal::new(125, 2);
    let trades = [
        sample(Side::Buy, 5, ExitReason::TakeProfit),
        paid,
        sample(Side::Buy, 0, ExitReason::Reset),
    ];
    let mut text = write_header("BTCUSDT", SessionSource::Live);
    for trade in &trades {
        text.push_str(&write_trade(trade));
    }
    let history = parse(&text).expect("round trip parses");
    assert_eq!(history.symbol.as_deref(), Some("BTCUSDT"));
    assert_eq!(history.source, Some(SessionSource::Live));
    assert_eq!(history.trades, trades.to_vec());
    assert!(history.problems.is_empty());
}

#[test]
fn broker_receipts_are_per_trade_and_a_torn_row_cannot_leak_its_account() {
    let trade = sample(Side::Buy, 5, ExitReason::Manual);
    let mut text = write_header("WINZ26", SessionSource::Broker(TradeMode::Unknown));
    text.push_str(write_account(TradeMode::Demo));
    text.push_str(&write_trade(&trade));
    text.push_str(write_account(TradeMode::Real));
    text.push_str(&write_trade(&trade));
    text.push_str("# account=demo\ntorn,row\n");
    text.push_str(&write_trade(&trade));
    text.push_str("# account=nonsense\n");
    text.push_str(&write_trade(&trade));
    let parsed = parse(&text).unwrap();
    assert_eq!(
        parsed.sources,
        [
            TradeMode::Demo,
            TradeMode::Real,
            TradeMode::Unknown,
            TradeMode::Unknown
        ]
        .map(|mode| Some(SessionSource::Broker(mode)))
    );
    assert_eq!(parsed.problems.len(), 2);
    assert_eq!(parsed.trades, vec![trade; 4]);
}

#[test]
fn the_session_source_round_trips_and_its_absence_stays_unrecorded() {
    let mut text = write_header("BTCUSDT", SessionSource::Replay);
    text.push_str(&write_trade(&sample(Side::Buy, 5, ExitReason::Manual)));
    let history = parse(&text).expect("parses");
    assert_eq!(history.source, Some(SessionSource::Replay));

    // A file from before `# source=` existed: unrecorded, not "live".
    let legacy = format!("# quantick-trades 4\n# symbol=X\n{HEADER}\n");
    let history = parse(&legacy).expect("legacy files still parse");
    assert_eq!(history.source, None, "unrecorded is not guessed");
    assert!(history.problems.is_empty());
}

#[test]
fn an_unknown_source_token_is_reported_and_stays_unrecorded() {
    let text = format!("# quantick-trades 4\n# symbol=X\n# source=backtest\n{HEADER}\n");
    let history = parse(&text).expect("the file still loads");
    assert_eq!(history.source, None);
    assert_eq!(history.problems.len(), 1);
    assert!(history.problems[0].message.contains("backtest"));
}

#[test]
fn a_version_1_file_still_loads_with_honest_unknowns() {
    let text = "# quantick-trades 1\n# symbol=WINQ26\n\
                    opened_ms,closed_ms,side,quantity,entry_price,exit_price,pnl_points,exit_reason\n\
                    1700000000000,1700000060000,long,2,100.5,103.25,5.5,take_profit\n";
    let history = parse(text).expect("version 1 still parses");
    assert_eq!(history.symbol.as_deref(), Some("WINQ26"));
    assert_eq!(history.trades.len(), 1);
    let trade = &history.trades[0];
    assert_eq!(trade.pnl_points, Decimal::new(55, 1));
    assert_eq!(trade.entry_agg_id, None, "v1 did not record it");
    assert_eq!(trade.exit_agg_id, None);
    assert_eq!(trade.mae_points, None, "unknown is not zero");
    assert_eq!(trade.mfe_points, None);
}

#[test]
fn a_version_2_journal_reads_fee_free_and_takes_appended_version_3_rows() {
    let mut paid = sample(Side::Buy, 5, ExitReason::Manual);
    paid.fees_points = Decimal::new(5, 1);
    let text = format!(
        "# quantick-trades 2\n# symbol=WINQ26\n{HEADER_V2}\n\
             1700000000000,1700000060000,long,2,100.5,103.25,5,manual,41,57,1.5,6\n{}",
        write_trade(&paid)
    );
    let history = parse(&text).expect("a version-2 journal still parses");
    assert!(history.problems.is_empty(), "{:?}", history.problems);
    assert_eq!(history.trades[0].fees_points, Decimal::ZERO);
    assert_eq!(history.trades[1], paid);
}

#[test]
fn a_version_3_row_cut_before_its_fee_is_torn_not_free() {
    let text = format!(
        "# quantick-trades 3\n# symbol=X\n{HEADER_V3}\n\
             1700000000000,1700000060000,long,2,100.5,103.25,5,manual,41,57,1.5,6\n"
    );
    let history = parse(&text).expect("the file still loads");
    assert!(history.trades.is_empty());
    assert!(
        history.problems[0]
            .message
            .contains("expected 13 or 14 fields")
    );
}

#[test]
fn origins_round_trip_and_a_client_name_cannot_break_its_row() {
    let named = |client: &str| ClosedTrade {
        origin: Some(TradeOrigin::Agent(client.to_owned())),
        ..sample(Side::Buy, 5, ExitReason::Manual)
    };
    let trader = ClosedTrade {
        origin: Some(TradeOrigin::Trader),
        ..sample(Side::Sell, -2, ExitReason::StopLoss)
    };
    let trades = [
        trader,
        named("claude"),
        named(" 50%, then\tsome "),
        named(""),
    ];
    let mut text = write_header("X", SessionSource::Live);
    for trade in &trades {
        text.push_str(&write_trade(trade));
    }
    assert!(text.contains(",trader\n") && text.contains(",agent:claude\n"));
    assert!(text.contains(",agent:%2050%25%2C%20then%09some%20\n"));
    let history = parse(&text).expect("round trips");
    assert!(history.problems.is_empty(), "{:?}", history.problems);
    assert_eq!(history.trades, trades.to_vec());
}

#[test]
fn a_version_3_row_reads_unrecorded_never_the_traders() {
    let mut agent = sample(Side::Buy, 5, ExitReason::Manual);
    agent.origin = Some(TradeOrigin::Agent("claude".to_owned()));
    let text = format!(
        "# quantick-trades 3\n# symbol=X\n{HEADER_V3}\n\
             1700000000000,1700000060000,long,2,100.5,103.25,5,manual,41,57,1.5,6,0\n{}",
        write_trade(&agent)
    );
    let history = parse(&text).expect("a version-3 journal still parses");
    assert!(history.problems.is_empty(), "{:?}", history.problems);
    assert_eq!(history.trades[0].origin, None, "unknown, not the trader");
    assert_eq!(
        history.trades[1], agent,
        "an appended version-4 row keeps its origin"
    );
}

#[test]
fn an_unreadable_origin_is_a_reported_row() {
    let mut text = write_header("X", SessionSource::Live);
    for cell in ["robot", "agent:%2", "agent:%ZZ", "agent:%FF"] {
        let row = write_trade(&sample(Side::Buy, 5, ExitReason::Manual));
        text.push_str(&row.replace(",0,\n", &format!(",0,{cell}\n")));
    }
    let history = parse(&text).expect("the file still loads");
    assert!(history.trades.is_empty());
    assert_eq!(history.problems.len(), 4);
    assert!(history.problems[0].message.contains("origin must be"));
}

#[test]
fn a_negative_fee_is_a_reported_row() {
    let mut text = write_header("X", SessionSource::Live);
    let row = write_trade(&sample(Side::Buy, 5, ExitReason::Manual));
    text.push_str(&row.replace(",6,0,\n", ",6,-1,\n"));
    let history = parse(&text).expect("the file still loads");
    assert!(history.trades.is_empty());
    assert!(history.problems[0].message.contains("fees_points"));
}

#[test]
fn a_v1_row_re_exports_with_empty_fields_not_invented_values() {
    let mut trade = sample(Side::Buy, 5, ExitReason::Manual);
    trade.entry_agg_id = None;
    trade.exit_agg_id = None;
    trade.mae_points = None;
    trade.mfe_points = None;
    let line = write_trade(&trade);
    assert!(
        line.trim_end().ends_with("manual,,,,,0,"),
        "unknown fields stay empty: {line}"
    );
    let mut text = write_header("X", SessionSource::Live);
    text.push_str(&line);
    let history = parse(&text).expect("round trips");
    assert_eq!(history.trades[0], trade);
}

#[test]
fn a_torn_final_line_costs_one_reported_row_not_the_file() {
    let mut text = write_header("WINQ26", SessionSource::Live);
    text.push_str(&write_trade(&sample(Side::Buy, 5, ExitReason::Manual)));
    // A crash mid-append leaves a partial row.
    text.push_str("1700000000000,17000");
    let history = parse(&text).expect("the file still loads");
    assert_eq!(history.trades.len(), 1);
    assert_eq!(history.problems.len(), 1);
    assert_eq!(
        history.problems[0].line, 6,
        "magic + symbol + source + header + row, then the tear"
    );
    assert!(history.problems[0].message.contains("expected 14 fields"));
}

#[test]
fn wrong_magic_is_fatal() {
    let error = parse("Date,Time,Price\n").expect_err("a replay tick file is not trade history");
    assert_eq!(error.line, 1);
    assert!(error.message.contains(FORMAT_NAME));
}

#[test]
fn unknown_version_is_fatal_not_guessed() {
    let error = parse("# quantick-trades 5\nopened_ms\n").expect_err("future versions are refused");
    assert!(
        error
            .message
            .contains("not a quantick-trades version 1 to 4 file")
    );
}

#[test]
fn missing_header_is_fatal() {
    let error = parse("# quantick-trades 2\n# symbol=X\n").expect_err("header required");
    assert!(error.message.contains("no column header"));
}

#[test]
fn a_v2_file_with_the_v1_header_is_fatal() {
    let error = parse(&format!("# quantick-trades 2\n{HEADER_V1}\n"))
        .expect_err("the header must match the declared version");
    assert!(error.message.contains("expected the column header"));
}

#[test]
fn unknown_exit_reason_is_a_problem_row() {
    let mut text = write_header("X", SessionSource::Live);
    text.push_str("1,2,long,1,100,101,1,liquidated,,,,,0,\n");
    let history = parse(&text).expect("file loads");
    assert!(history.trades.is_empty());
    assert!(history.problems[0].message.contains("liquidated"));
}

fn at(opened_ms: i64, closed_ms: i64) -> TradeRef {
    TradeRef {
        opened_ms,
        closed_ms,
        nth: 0,
    }
}

#[test]
fn a_name_and_tags_round_trip_through_comment_lines() {
    let trade = sample(Side::Buy, 5, ExitReason::TakeProfit);
    let times = at(trade.opened_ms, trade.closed_ms);
    let mut text = write_header("WINZ26", SessionSource::Replay);
    text.push_str(&write_trade(&trade));
    text.push_str(&write_name("  Morning fade\npractice "));
    let tags = normalize_tags(["#MSC", "fade", "#msc"]).expect("valid tags");
    text.push_str(&write_tags(times, &tags));
    let history = parse(&text).expect("parses");
    assert_eq!(history.name.as_deref(), Some("Morning fade practice"));
    assert_eq!(
        history.tags.get(&times),
        Some(&vec!["msc".to_owned(), "fade".to_owned()])
    );
    assert_eq!(history.trades, vec![trade], "the columns are untouched");
    assert!(history.problems.is_empty());
}

#[test]
fn the_last_name_and_tags_line_wins_and_an_empty_one_clears() {
    let times = at(1, 2);
    let mut text = write_header("X", SessionSource::Live);
    text.push_str(&write_name("first"));
    text.push_str(&write_tags(times, &["a".to_owned()]));
    text.push_str(&write_tags(at(3, 4), &["keep".to_owned()]));
    text.push_str(&write_name("second"));
    text.push_str(&write_tags(times, &["b".to_owned(), "c".to_owned()]));
    let history = parse(&text).expect("parses");
    assert_eq!(history.name.as_deref(), Some("second"));
    assert_eq!(
        history.tags.get(&times),
        Some(&vec!["b".to_owned(), "c".to_owned()])
    );
    assert_eq!(history.tags.get(&at(3, 4)), Some(&vec!["keep".to_owned()]));

    text.push_str(&write_name(""));
    text.push_str(&write_tags(times, &[]));
    let history = parse(&text).expect("parses");
    assert_eq!(history.name, None, "an empty name clears it");
    assert!(
        !history.tags.contains_key(&times),
        "no tags clears the trade"
    );
    assert!(history.tags.contains_key(&at(3, 4)), "and only that trade");
}

/// Two partial closes of one position share both times; each keeps its
/// own tags, and the line for the first is the one older files wrote.
#[test]
fn trades_sharing_their_times_are_tagged_one_by_one() {
    let trade = sample(Side::Buy, 5, ExitReason::TakeProfit);
    let mut text = write_header("X", SessionSource::Live);
    text.push_str(&write_trade(&trade));
    text.push_str(&write_trade(&trade));
    let parsed = parse(&text).expect("parses");
    let refs = parsed.refs();
    assert_eq!(refs[0], at(trade.opened_ms, trade.closed_ms));
    assert_eq!(refs[1].nth, 1, "the second close of the same times");
    assert_eq!(
        write_tags(refs[0], &[]),
        format!("# tags={}:{}\n", trade.opened_ms, trade.closed_ms)
    );
    text.push_str(&write_tags(refs[1], &["scale".to_owned()]));
    text.push_str(&write_tags(refs[0], &["entry".to_owned()]));
    let parsed = parse(&text).expect("parses");
    assert_eq!(parsed.tags.get(&refs[0]), Some(&vec!["entry".to_owned()]));
    assert_eq!(parsed.tags.get(&refs[1]), Some(&vec!["scale".to_owned()]));
    assert!(parsed.problems.is_empty());
    assert!(
        parse(&format!("{text}# tags=1:2:3:4 #a\n"))
            .expect("parses")
            .problems
            .len()
            == 1,
        "a fourth field is not a trade"
    );
}

#[test]
fn a_file_without_metadata_has_no_name_and_no_tags() {
    let mut text = write_header("X", SessionSource::Live);
    text.push_str(&write_trade(&sample(Side::Buy, 5, ExitReason::Manual)));
    let history = parse(&text).expect("parses");
    assert_eq!(history.name, None);
    assert!(history.tags.is_empty());
}

#[test]
fn a_bad_tags_line_is_reported_and_the_rest_still_loads() {
    let mut text = write_header("X", SessionSource::Live);
    text.push_str("# tags=17000 #a\n");
    text.push_str("# tags=1:2 #a,b\n");
    text.push_str(&write_trade(&sample(Side::Buy, 5, ExitReason::Manual)));
    let history = parse(&text).expect("parses");
    assert_eq!(history.trades.len(), 1);
    assert_eq!(history.problems.len(), 2);
    assert!(history.tags.is_empty());
}

#[test]
fn tags_are_one_lowercase_word_and_bounded() {
    assert_eq!(normalize_tag("##Fade"), Some("fade".to_owned()));
    assert_eq!(normalize_tag("two words"), None);
    assert_eq!(normalize_tag("a,b"), None);
    assert_eq!(normalize_tag("#"), None);
    assert_eq!(normalize_tag(&"x".repeat(MAX_TAG_CHARS + 1)), None);
    let many: Vec<String> = (0..=MAX_TAGS_PER_TRADE).map(|i| format!("t{i}")).collect();
    assert!(normalize_tags(many.iter().map(String::as_str)).is_err());
    assert_eq!(
        clean_session_name(&"n".repeat(MAX_SESSION_NAME_CHARS + 5))
            .chars()
            .count(),
        MAX_SESSION_NAME_CHARS
    );
}

#[test]
fn comments_and_blank_lines_are_tolerated_between_rows() {
    let mut text = write_header("X", SessionSource::Live);
    text.push('\n');
    text.push_str("# a note a human left\n");
    text.push_str(&write_trade(&sample(Side::Sell, 7, ExitReason::TakeProfit)));
    let history = parse(&text).expect("file loads");
    assert_eq!(history.trades.len(), 1);
    assert!(history.problems.is_empty());
}
