use super::*;

fn request() -> DownloadRequest {
    DownloadRequest {
        symbol: "WINQ26".to_string(),
        day: Some("2026-08-12".to_string()),
        context_sessions: 5,
        out_dir: PathBuf::from("/replay"),
        answers: Vec::new(),
    }
}

fn source() -> ManifestSource {
    ManifestSource::new(
        quantick_sources::config::provider_manifest(quantick_sources::config::METATRADER),
        Some(Path::new("/docs/Quantick")),
    )
}

#[test]
fn a_request_becomes_the_command_s_arguments() {
    let base = ["--symbol", "WINQ26", "--out", "/replay"];
    let asked = |day: Option<&str>, context_sessions, answers: &[(&str, &str)]| {
        let request = DownloadRequest {
            day: day.map(str::to_string),
            context_sessions,
            answers: (answers.iter())
                .map(|(key, value)| (key.to_string(), value.to_string()))
                .collect(),
            ..request()
        };
        ManifestSource::arguments(&request)
    };
    let rows: [(&str, Vec<String>, &[&str]); 4] = [
        (
            "a day and its run-up",
            asked(Some("2026-08-12"), 5, &[]),
            &["--day", "2026-08-12", "--context-sessions", "5"],
        ),
        (
            "the day before states its zero: an omitted flag downloads five",
            asked(Some("2026-08-11"), 0, &[]),
            &["--day", "2026-08-11", "--context-sessions", "0"],
        ),
        ("a probe names no day", asked(None, 5, &[]), &["--probe"]),
        (
            "an answered question",
            asked(None, 5, &[("utc-offset-s", "-10800")]),
            &["--utc-offset-s", "-10800", "--probe"],
        ),
    ];
    for (case, args, tail) in rows {
        let wanted: Vec<&str> = base.iter().chain(tail).copied().collect();
        assert_eq!(args, wanted, "{case}");
    }
}

#[test]
fn the_built_in_command_runs_its_script_with_the_user_s_data_folder() {
    let mut source = source();
    source.roots = vec![PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")];
    let commands = source.commands(&request()).expect("the exporter is here");
    let first = commands.first().expect("an interpreter to try");
    assert_eq!(first.get_program(), "python");
    let script = first.get_args().next().expect("the script");
    assert!(Path::new(script).ends_with("tools/mt5/export_session.py"));
    let dir = (first.get_envs()).find(|(key, _)| *key == "QUANTICK_PLUGIN_DATA_DIR");
    assert_eq!(
        dir.and_then(|(_, value)| value),
        Some("/docs/Quantick".as_ref())
    );
    assert_eq!(source.provider(), "metatrader");
}

#[test]
fn a_missing_script_says_where_to_put_it() {
    let mut source = source();
    source.roots = vec![PathBuf::from("/nowhere")];
    let err = source
        .commands(&request())
        .expect_err("there is no exporter under /nowhere");
    assert_eq!(
        err,
        DownloadError::ScriptMissing {
            looked_for: "tools/mt5/export_session.py".to_string()
        }
    );
    assert!(err.advice().contains("repository"), "{}", err.advice());
}

#[test]
fn a_several_day_request_is_rebuilt_from_its_frozen_template() {
    let request = DownloadRequest {
        symbol: "WINV26".to_string(),
        day: Some("2026-08-27".to_string()),
        context_sessions: 5,
        out_dir: PathBuf::from("replay"),
        answers: vec![("utc-offset-s".to_string(), "-10800".to_string())],
    };
    let again = DownloadRequest::for_day(&request.template(), "2026-08-27".to_string());
    assert_eq!(again, request);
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

/// A command that stays alive for a minute and says nothing on stderr.
struct Silent;

impl SessionSource for Silent {
    fn label(&self) -> String {
        "silent".to_string()
    }

    fn provider(&self) -> &'static str {
        "silent"
    }

    fn commands(&self, _: &DownloadRequest) -> Result<Vec<Command>, DownloadError> {
        let (program, args): (_, &[&str]) = if cfg!(windows) {
            ("ping", &["-n", "60", "127.0.0.1"])
        } else {
            ("sleep", &["60"])
        };
        let mut command = Command::new(program);
        command.args(args);
        Ok(vec![command])
    }
}

#[test]
fn cancel_ends_a_command_that_says_nothing() {
    let job = run(&Silent, &request()).expect("launches");
    std::thread::sleep(Duration::from_millis(200));
    job.cancel();
    // The sender drops only once the process has been waited on.
    assert_eq!(
        job.events.recv_timeout(Duration::from_secs(10)),
        Err(RecvTimeoutError::Disconnected)
    );
}
