use super::*;

fn parse(line: &str) -> Option<ReplayAnswer> {
    let answer = serde_json::from_str::<ReplayAnswer>(line).ok();
    answer.map(ReplayAnswer::checked)
}

fn failed(line: &str) -> (bool, Option<ReplayAsk>) {
    match parse(line) {
        Some(ReplayAnswer::Failed { every_day, ask, .. }) => (every_day, ask),
        other => panic!("{line}: not a failure: {other:?}"),
    }
}

#[test]
fn each_line_reads_as_its_answer() {
    let rows = [
        (
            r#"{"replay":"days","symbol":"ABC","days":[{"day":"2026-03-16"}],"extra":1}"#,
            ReplayAnswer::Days {
                symbol: "ABC".into(),
                days: vec![ReplayDay {
                    day: "2026-03-16".into(),
                    detail: "trades".into(),
                    bytes: None,
                }],
            },
        ),
        (
            r#"{"replay":"progress","trades":9,"event_code":"ANY"}"#,
            ReplayAnswer::Progress {
                trades: 9,
                bytes: None,
                total_bytes: None,
            },
        ),
        (
            r#"{"replay":"context","sessions":2,"complete":false}"#,
            ReplayAnswer::Context {
                sessions: 2,
                complete: false,
            },
        ),
        (
            r#"{"replay":"done","tape":"ABC/2026-03-16.csv"}"#,
            ReplayAnswer::Done {
                tape: "ABC/2026-03-16.csv".into(),
            },
        ),
        (
            r#"{"replay":"failed","headline":"no"}"#,
            ReplayAnswer::Failed {
                headline: "no".into(),
                fix: None,
                every_day: false,
                ask: None,
            },
        ),
    ];
    for (line, answer) in rows {
        assert_eq!(parse(line), Some(answer), "{line}");
    }
}

#[test]
fn anything_else_is_a_log_line() {
    for line in [
        "",
        "Traceback (most recent call last):",
        r#"{"event_code":"EXPORT_STARTED"}"#,
        r#"{"replay":"something_new"}"#,
        r#"{"replay":"progress"}"#,
        r#"{"replay":"failed"}"#,
    ] {
        assert_eq!(parse(line), None, "{line}");
    }
}

#[test]
fn a_question_is_asked_only_when_its_answer_can_be_passed_back() {
    let line = |key: &str, choices: &str| {
        format!(
            r#"{{"replay":"failed","headline":"h","every_day":true,"ask":{{"key":"{key}","label":"L","choices":{choices}}}}}"#
        )
    };
    let one = r#"[{"value":"1","label":"one"}]"#;
    let (every_day, ask) = failed(&line("utc-offset-s", one));
    assert!(every_day);
    assert_eq!(ask.map(|ask| ask.key).as_deref(), Some("utc-offset-s"));
    for (key, choices) in [
        ("day", one),
        ("out", one),
        ("-x", one),
        ("a b", one),
        ("", one),
        ("clock", "[]"),
    ] {
        let (every_day, ask) = failed(&line(key, choices));
        assert!(every_day && ask.is_none(), "{key} {choices}");
    }
}
