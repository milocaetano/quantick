use super::*;

#[test]
fn a_missing_package_names_the_command_that_fixes_it() {
    let report = report_for_line(
        r#"{"event_code":"BRIDGE_NO_MT5_PACKAGE","hint":"pip install MetaTrader5"}"#,
    )
    .expect("a user-visible report");
    assert_eq!(report.severity, BridgeSeverity::Attention);
    let step = report.next_step.expect("attention always has a next step");
    assert!(step.contains("pip install MetaTrader5"), "step was: {step}");
}

#[test]
fn an_unknown_contract_is_named_in_the_headline() {
    let report = report_for_line(
        r#"{"event_code":"BRIDGE_SYMBOL_NOT_FOUND","symbol":"WINZ99","hint":"check"}"#,
    )
    .expect("a user-visible report");
    assert!(
        report.headline.contains("WINZ99"),
        "headline was: {}",
        report.headline
    );
    assert_eq!(
        report.unlisted_symbol.as_deref(),
        Some("WINZ99"),
        "the contract travels as a field, never parsed back out of the words"
    );
}

#[test]
fn only_a_named_missing_contract_is_reported_unlisted() {
    let unlisted = |line: &str| {
        report_for_line(line)
            .expect("a user-visible report")
            .unlisted_symbol
    };
    assert_eq!(
        unlisted(r#"{"event_code":"BRIDGE_SYMBOL_NOT_FOUND"}"#),
        None
    );
    assert_eq!(
        unlisted(r#"{"event_code":"BRIDGE_SYMBOL_NOT_FOUND","symbol":""}"#),
        None
    );
    for line in [
        r#"{"event_code":"BRIDGE_SYMBOL_SELECT_FAILED","symbol":"WINV26"}"#,
        r#"{"event_code":"BRIDGE_BOOK_SUBSCRIBE_FAILED","symbol":"WINV26"}"#,
        r#"{"event_code":"BRIDGE_SESSION_STARTED","symbol":"WINV26"}"#,
    ] {
        assert_eq!(unlisted(line), None, "line: {line}");
    }
}

#[test]
fn a_symbol_less_line_still_reads_as_a_sentence() {
    // The field is optional in the protocol; the report must not print an
    // empty gap where the contract name would go.
    let report = report_for_line(r#"{"event_code":"BRIDGE_SYMBOL_NOT_FOUND"}"#)
        .expect("a user-visible report");
    assert!(report.headline.contains("that contract"));
    // An empty string counts as absent, not as a contract called "".
    let empty = report_for_line(r#"{"event_code":"BRIDGE_SYMBOL_NOT_FOUND","symbol":""}"#)
        .expect("a user-visible report");
    assert_eq!(empty.headline, report.headline);
}

#[test]
fn progress_lines_ask_for_nothing() {
    for line in [
        r#"{"event_code":"BRIDGE_STARTING","symbol":"WINQ26"}"#,
        r#"{"event_code":"BRIDGE_SESSION_STARTED","symbol":"WINQ26","book":true}"#,
        r#"{"event_code":"BRIDGE_DISCONNECTED","reason":"eof"}"#,
    ] {
        let report = report_for_line(line).expect("a user-visible report");
        assert_eq!(report.severity, BridgeSeverity::Progress, "line: {line}");
        assert!(report.next_step.is_none(), "line: {line}");
    }
}

/// The distinction a caller leans on to decide whether a bridge that died
/// already said why. Mirrors `plugins/metatrader/bridge/quantick_bridge.py`: everything
/// that raises `BridgeExit` ends the session; the DOM warning does not.
#[test]
fn only_the_codes_that_stop_the_bridge_end_the_session() {
    let ends = |line: &str| {
        report_for_line(line)
            .expect("a user-visible report")
            .ends_session
    };
    for line in [
        r#"{"event_code":"BRIDGE_NO_MT5_PACKAGE"}"#,
        r#"{"event_code":"BRIDGE_TERMINAL_ATTACH_FAILED"}"#,
        r#"{"event_code":"BRIDGE_TERMINAL_LOST","symbol":"WINZ26"}"#,
        r#"{"event_code":"BRIDGE_SYMBOL_NOT_FOUND","symbol":"WINQ26"}"#,
        r#"{"event_code":"BRIDGE_SYMBOL_SELECT_FAILED","symbol":"WINQ26"}"#,
        r#"{"event_code":"BRIDGE_UTC_OFFSET_UNKNOWN"}"#,
    ] {
        assert!(ends(line), "this one exits the process: {line}");
    }
    // Needs the user *and* keeps streaming: the heatmap stays empty while
    // trades carry on. Treating it as "explained itself" would silence
    // every later crash of the same bridge.
    assert!(!ends(
        r#"{"event_code":"BRIDGE_BOOK_SUBSCRIBE_FAILED","symbol":"WDO$"}"#
    ));
    // Same shape for the two the opening block can raise: the trader has
    // less than the whole session and a way to get the rest, but the tape
    // is streaming and killing the session would cost them that too.
    assert!(!ends(
        r#"{"event_code":"BRIDGE_BACKFILL_TRUNCATED","symbol":"WINV26","sending":4000000}"#
    ));
    assert!(!ends(
        r#"{"event_code":"BRIDGE_BACKFILL_WALK_FAILED","symbol":"WINV26"}"#
    ));
    for line in [
        r#"{"event_code":"BRIDGE_STARTING"}"#,
        r#"{"event_code":"BRIDGE_SESSION_STARTED","symbol":"WINQ26"}"#,
        r#"{"event_code":"BRIDGE_DISCONNECTED"}"#,
        r#"{"event_code":"BRIDGE_BACKFILL_FAILED"}"#,
        r#"{"event_code":"BRIDGE_UTC_OFFSET_MARKET_QUIET"}"#,
    ] {
        assert!(!ends(line), "progress never ends the session: {line}");
    }
}

#[test]
fn a_book_less_symbol_says_what_is_lost_and_what_still_works() {
    let report = report_for_line(
        r#"{"event_code":"BRIDGE_BOOK_SUBSCRIBE_FAILED","symbol":"WDO$","mt5_error":"(0)"}"#,
    )
    .expect("a user-visible report");
    assert_eq!(report.severity, BridgeSeverity::Attention);
    let step = report.next_step.expect("attention always has a next step");
    assert!(step.contains("Trades keep streaming"), "step was: {step}");
}

#[test]
fn a_cut_session_says_what_arrived_and_how_to_reach_the_rest() {
    let report = report_for_line(
        r#"{"event_code":"BRIDGE_BACKFILL_TRUNCATED","symbol":"WINV26","found":9000000,"sending":4000000,"action":"keep_newest"}"#,
    )
    .expect("a user-visible report");
    assert_eq!(report.severity, BridgeSeverity::Attention);
    assert!(
        report.headline.contains("4\u{202f}000\u{202f}000"),
        "the trader is told how much they have, grouped: {}",
        report.headline
    );
    let step = report.next_step.expect("attention always has a next step");
    assert!(
        step.contains("+ older"),
        "and the way back to the rest of the day: {step}"
    );
}

#[test]
fn a_cut_with_no_count_still_says_something_true() {
    // The bridge always sends `sending`, but a report that reads a field
    // must never depend on one: a line from an older bridge would
    // otherwise translate into a sentence with a hole in it.
    let report = report_for_line(r#"{"event_code":"BRIDGE_BACKFILL_TRUNCATED","symbol":"WINV26"}"#)
        .expect("a user-visible report");
    assert!(
        report.headline.contains("larger than quantick opens with"),
        "headline was: {}",
        report.headline
    );
}

#[test]
fn a_hostile_count_is_grouped_rather_than_panicked_on() {
    // The bound the formatter reads is untrusted: `i64::MIN.abs()` panics,
    // and this line is the shape a garbled bridge stderr takes.
    let report = report_for_line(
        r#"{"event_code":"BRIDGE_BACKFILL_TRUNCATED","symbol":"X","sending":-9223372036854775808}"#,
    )
    .expect("a user-visible report");
    assert!(
        report.headline.contains('X'),
        "headline was: {}",
        report.headline
    );
}

#[test]
fn noise_reports_nothing_and_never_panics() {
    for line in [
        "",
        "   ",
        "Traceback (most recent call last):",
        "  File \"quantick_bridge.py\", line 1, in <module>",
        "{not json",
        "[]",
        "{}",
        r#"{"event_code":42}"#,
        r#"{"event_code":"BRIDGE_BOOK_STATS","images_sent":10}"#,
    ] {
        assert!(report_for_line(line).is_none(), "line: {line}");
    }
}

#[test]
fn the_event_code_is_readable_on_its_own() {
    assert_eq!(
        event_code_of(r#"{"event_code":"BRIDGE_BOOK_STATS","images_sent":1}"#).as_deref(),
        Some("BRIDGE_BOOK_STATS")
    );
    assert_eq!(event_code_of("not json"), None);
}

/// Whether it never started or went away mid-session, a closed terminal
/// reads the same on the tab — and the same words an operator matches.
#[test]
fn a_terminal_that_is_down_says_metatrader_is_not_running() {
    for code in TERMINAL_DOWN_CODES {
        let report = report_for_line(&format!(r#"{{"event_code":"{code}"}}"#))
            .expect("a user-visible report");
        assert_eq!(report.headline, TERMINAL_NOT_RUNNING);
        assert_eq!(report.severity, BridgeSeverity::Attention);
        // Word for word: a lost line continuation once left a run of
        // spaces in the middle of this sentence.
        assert_eq!(
            report.next_step.as_deref(),
            Some(
                "Open the MetaTrader 5 terminal and log in \u{2014} quantick keeps \
                     retrying, and fills in what the chart missed once it is back."
            )
        );
    }
}

#[test]
fn every_attention_carries_a_step_and_every_progress_does_not() {
    // The invariant the UI leans on: an amber card always has something to
    // do under it. Checked across the whole table rather than per case.
    const LINES: [&str; 10] = [
        r#"{"event_code":"BRIDGE_NO_MT5_PACKAGE"}"#,
        r#"{"event_code":"BRIDGE_TERMINAL_ATTACH_FAILED"}"#,
        r#"{"event_code":"BRIDGE_SYMBOL_NOT_FOUND","symbol":"WINQ26"}"#,
        r#"{"event_code":"BRIDGE_SYMBOL_SELECT_FAILED","symbol":"WINQ26"}"#,
        r#"{"event_code":"BRIDGE_UTC_OFFSET_UNKNOWN"}"#,
        r#"{"event_code":"BRIDGE_BOOK_SUBSCRIBE_FAILED","symbol":"WINQ26"}"#,
        r#"{"event_code":"BRIDGE_STARTING"}"#,
        r#"{"event_code":"BRIDGE_UTC_OFFSET_MARKET_QUIET"}"#,
        r#"{"event_code":"BRIDGE_SESSION_STARTED","symbol":"WINQ26"}"#,
        r#"{"event_code":"BRIDGE_BACKFILL_FAILED"}"#,
    ];
    for line in LINES {
        let report = report_for_line(line).expect("a user-visible report");
        assert!(!report.headline.is_empty(), "line: {line}");
        match report.severity {
            BridgeSeverity::Attention => {
                let step = report.next_step.unwrap_or_default();
                assert!(!step.is_empty(), "no next step for: {line}");
            }
            BridgeSeverity::Progress => {
                assert!(report.next_step.is_none(), "line: {line}");
            }
        }
    }
}
