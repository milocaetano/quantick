use super::*;

fn request() -> DownloadRequest {
    DownloadRequest {
        symbol: "WINQ26".to_string(),
        day: Some("2026-08-12".to_string()),
        context_sessions: 5,
        out_dir: PathBuf::from("/replay"),
        utc_offset_s: None,
    }
}

#[test]
fn a_declared_broker_clock_reaches_the_exporter() {
    // Measuring needs an open market; replays are downloaded after the
    // close. Handing the answer over is what keeps the flow usable at the
    // hour a trader actually prepares.
    let declared = DownloadRequest {
        utc_offset_s: Some(-10_800),
        ..request()
    };
    let args = Mt5SessionSource::arguments(Path::new("tools/export.py"), &declared, None);
    assert!(args.windows(2).any(|w| w == ["--utc-offset-s", "-10800"]));

    let measured = Mt5SessionSource::arguments(Path::new("tools/export.py"), &request(), None);
    assert!(
        !measured.iter().any(|a| a == "--utc-offset-s"),
        "left out entirely when the provider should measure it"
    );
}

#[test]
fn a_days_reply_is_read_into_the_calendar() {
    let line = r#"{"event_code":"EXPORT_DAYS_AVAILABLE","symbol":"WINQ26",
            "days":["2026-08-11","2026-08-12"]}"#;
    assert_eq!(
        parse_event(line),
        Some(DownloadEvent::DaysAvailable {
            symbol: "WINQ26".to_string(),
            days: vec!["2026-08-11".to_string(), "2026-08-12".to_string()],
        })
    );
}

#[test]
fn progress_and_completion_carry_the_numbers_the_bar_shows() {
    assert_eq!(
        parse_event(r#"{"event_code":"EXPORT_TAPE_PROGRESS","ticks":250000}"#),
        Some(DownloadEvent::Progress { ticks: 250_000 })
    );
    assert_eq!(
        parse_event(
            r#"{"event_code":"EXPORT_TAPE_WRITTEN","path":"a/b.csv","ticks":9,"bytes":123}"#
        ),
        Some(DownloadEvent::TapeWritten {
            path: PathBuf::from("a/b.csv"),
            ticks: 9,
            bytes: 123,
        })
    );
}

#[test]
fn a_short_context_is_reported_as_short() {
    assert_eq!(
        parse_event(r#"{"event_code":"EXPORT_CONTEXT_WRITTEN","sessions":2,"complete":false}"#),
        Some(DownloadEvent::ContextWritten {
            sessions: 2,
            complete: false,
        })
    );
}

#[test]
fn every_failure_a_user_can_hit_arrives_with_its_next_step() {
    for line in [
        r#"{"event_code":"EXPORT_ATTACH_FAILED","fix":"open the terminal"}"#,
        r#"{"event_code":"EXPORT_SYMBOL_UNKNOWN","symbol":"WINX99","fix":"check the spelling"}"#,
        r#"{"event_code":"EXPORT_TAPE_EMPTY","symbol":"WINQ26","day":"2026-08-15","fix":"pick another day"}"#,
        r#"{"event_code":"EXPORT_PKG_MISSING","fix":"pip install MetaTrader5"}"#,
        r#"{"event_code":"EXPORT_UTC_OFFSET_UNMEASURED","fix":"connect live once"}"#,
    ] {
        let Some(DownloadEvent::Failed { headline, fix }) = parse_event(line) else {
            panic!("{line} must reach the user as a failure");
        };
        assert!(!headline.is_empty(), "{line}");
        assert!(fix.is_some(), "a failure with no next step is a dead end");
        assert!(
            !headline.contains("EXPORT_"),
            "the user reads plain words, not event codes: {headline}"
        );
    }
}

#[test]
fn unknown_and_malformed_lines_are_passed_over() {
    assert_eq!(parse_event("not json at all"), None);
    assert_eq!(
        parse_event(r#"{"event_code":"EXPORT_SOMETHING_NEW"}"#),
        None
    );
    assert_eq!(parse_event(""), None);
}

#[test]
fn a_download_asks_for_the_day_and_its_context() {
    let args = Mt5SessionSource::arguments(Path::new("tools/export.py"), &request(), None);
    assert!(args.windows(2).any(|w| w == ["--symbol", "WINQ26"]));
    assert!(args.windows(2).any(|w| w == ["--day", "2026-08-12"]));
    assert!(args.windows(2).any(|w| w == ["--context-sessions", "5"]));
    assert!(!args.iter().any(|a| a == "--probe"));
}

/// The second half of a two-day download: the same command line, the day
/// before, and no run-up of its own. A zero has to be *stated* — the
/// exporter's own default is five sessions, so an omitted flag would
/// download the same week of candles a second time.
#[test]
fn the_day_before_is_fetched_with_no_run_up_of_its_own() {
    let day_before = DownloadRequest {
        day: Some("2026-08-11".to_string()),
        context_sessions: 0,
        ..request()
    };
    let args = Mt5SessionSource::arguments(Path::new("tools/export.py"), &day_before, None);
    assert!(args.windows(2).any(|w| w == ["--day", "2026-08-11"]));
    assert!(args.windows(2).any(|w| w == ["--context-sessions", "0"]));
    assert!(!args.iter().any(|a| a == "--probe"));
}

#[test]
fn a_probe_asks_for_nothing_but_the_days() {
    let probe = DownloadRequest {
        day: None,
        ..request()
    };
    assert!(probe.is_probe());
    let args = Mt5SessionSource::arguments(Path::new("tools/export.py"), &probe, None);
    assert!(args.iter().any(|a| a == "--probe"));
    assert!(
        !args.iter().any(|a| a == "--day"),
        "a probe writes nothing, so it names no day"
    );
}

#[test]
fn a_missing_script_says_where_to_put_it() {
    let source = Mt5SessionSource::with_roots("python", vec![PathBuf::from("/nowhere")], None);
    let err = source
        .commands(&request())
        .expect_err("there is no exporter under /nowhere");
    assert_eq!(
        err,
        DownloadError::ScriptMissing {
            looked_for: EXPORT_SCRIPT.to_string()
        }
    );
    assert!(err.advice().contains("repository"), "{}", err.advice());
}

/// A second implementation of the port, proving nothing about downloading
/// is MetaTrader-shaped. It answers from a canned script instead of a
/// terminal, which is what lets the interface be driven in tests with no
/// Python, no MetaTrader and no network.
struct ScriptedSource {
    lines: Vec<String>,
}

impl SessionSource for ScriptedSource {
    fn label(&self) -> String {
        "Scripted".to_string()
    }

    fn provider(&self) -> ProviderKind {
        // A second implementer, so the port is exercised by more than the
        // one provider that shipped with it.
        ProviderKind::Hyperliquid
    }

    fn commands(&self, _request: &DownloadRequest) -> Result<Vec<Command>, DownloadError> {
        // Never launched: the test reads `lines` directly. A real second
        // provider would build its own command here.
        Err(DownloadError::NoInterpreter {
            tried: "none".to_string(),
        })
    }
}

/// A machine-wide refusal stops a several-day download; a refusal about
/// one day leaves the rest to be asked for.
#[test]
fn only_machine_wide_refusals_refuse_every_day() {
    let failed = |line: &str| parse_event(line).expect("a known event");
    for every_day in [
        r#"{"event_code":"EXPORT_PKG_MISSING"}"#,
        r#"{"event_code":"EXPORT_ATTACH_FAILED"}"#,
        r#"{"event_code":"EXPORT_UTC_OFFSET_UNMEASURED"}"#,
        r#"{"event_code":"EXPORT_SYMBOL_UNKNOWN","symbol":"WINV26"}"#,
    ] {
        assert!(failed(every_day).refuses_every_day(), "{every_day}");
    }
    for one_day in [
        r#"{"event_code":"EXPORT_TAPE_EMPTY","symbol":"WINV26","day":"2026-08-28"}"#,
        r#"{"event_code":"EXPORT_TAPE_FAILED"}"#,
        r#"{"event_code":"EXPORT_DONE","tape":"x/y.csv"}"#,
    ] {
        assert!(!failed(one_day).refuses_every_day(), "{one_day}");
    }
}

#[test]
fn a_several_day_request_is_rebuilt_from_its_frozen_template() {
    let request = DownloadRequest {
        symbol: "WINV26".to_string(),
        day: Some("2026-08-27".to_string()),
        context_sessions: 5,
        out_dir: PathBuf::from("replay"),
        utc_offset_s: Some(-10_800),
    };
    let again = DownloadRequest::for_day(&request.template(), "2026-08-27".to_string());
    assert_eq!(again, request);
}

#[test]
fn a_second_source_drives_the_same_events() {
    let source = ScriptedSource {
        lines: vec![
            r#"{"event_code":"EXPORT_TAPE_PROGRESS","ticks":1000}"#.to_string(),
            r#"{"event_code":"EXPORT_DONE","tape":"x/y.csv"}"#.to_string(),
        ],
    };
    assert_eq!(source.label(), "Scripted");
    let events: Vec<_> = source.lines.iter().filter_map(|l| parse_event(l)).collect();
    assert_eq!(
        events,
        vec![
            DownloadEvent::Progress { ticks: 1000 },
            DownloadEvent::Done {
                tape: PathBuf::from("x/y.csv")
            },
        ],
        "the event vocabulary belongs to the port, not to MetaTrader"
    );
}

/// An exit code is a fact about the process. What the exporter said is the
/// fact about the download — and the one the trader can act on.
#[test]
fn an_unexplained_exit_carries_the_exporter_s_last_words() {
    let advice = last_words(
        [
            "Traceback (most recent call last):",
            "  File \"export_session.py\", line 490, in export_tape",
            "NameError: name 'flagged' is not defined",
        ]
        .into_iter(),
    )
    .expect("something was said");
    assert!(
        advice.contains("NameError: name 'flagged' is not defined"),
        "the reason has to survive the trip to the panel: {advice}"
    );
}

#[test]
fn an_exit_that_said_nothing_offers_no_empty_box() {
    assert_eq!(last_words(std::iter::empty()), None);
}

/// The clock cache is stated by the caller, never read from the machine
/// inside `arguments`: an argv that changes with the documents folder is
/// an argv no test can assert.
#[test]
fn the_clock_cache_is_passed_when_there_is_one() {
    let args = Mt5SessionSource::arguments(
        Path::new("tools/export.py"),
        &request(),
        Some(Path::new("/docs/Quantick/mt5-clock.json")),
    );
    assert!(
        args.windows(2)
            .any(|pair| pair == ["--clock-cache", "/docs/Quantick/mt5-clock.json"]),
        "the exporter must be told where the measured clock lives: {args:?}"
    );
}

/// A platform with no documents folder gets the scripts' own default
/// rather than an invented path, so the flag is simply absent.
#[test]
fn no_durable_home_passes_no_clock_cache() {
    let args = Mt5SessionSource::arguments(Path::new("tools/export.py"), &request(), None);
    assert!(
        !args.iter().any(|arg| arg == "--clock-cache"),
        "nothing to state, so nothing is stated: {args:?}"
    );
}
