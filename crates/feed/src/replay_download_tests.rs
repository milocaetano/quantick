use super::*;
use quantick_sources::config::{METATRADER, provider_manifest};
use quantick_sources::plugin::PluginReplay;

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

/// An installed plugin's command is started only as its live program is, and
/// not at all once the plugin is off.
#[test]
fn a_plugin_s_command_starts_only_from_its_own_folder_as_declared() {
    let scratch = crate::scratch::ScratchDir::new("replay_plugin_command");
    let folder = scratch.path().join("plugins").join("replay-rules");
    std::fs::create_dir_all(&folder).expect("folder");
    let tool = if cfg!(windows) { "tool.exe" } else { "tool" };
    std::fs::write(folder.join(tool), "x").expect("program");
    std::fs::write(scratch.path().join("plugins").join(tool), "x").expect("neighbour");
    let manifest = |program: String| {
        let mut manifest = provider_manifest(METATRADER).clone();
        manifest.id = "replay-rules".to_owned();
        manifest.replay = Some(PluginReplay {
            command: vec![program, "replay".to_owned()],
        });
        manifest
    };
    let start = |program: String, hash: Option<&str>| {
        let hash = hash.map(str::to_owned);
        ManifestSource::installed(manifest(program), folder.clone(), hash).commands(&request())
    };

    let commands = start("tool".to_owned(), None).expect("its own program");
    let args: Vec<_> = commands[0].get_args().collect();
    assert_eq!(args[..3], ["replay", "--symbol", "WINQ26"]);
    assert_eq!(commands[0].get_current_dir(), Some(folder.as_path()));
    assert!(
        commands[0]
            .get_envs()
            .any(|(key, value)| { key == "QUANTICK_PLUGIN_DATA_DIR" && value.is_some() })
    );

    let wrong = "0".repeat(64);
    for (case, program, hash) in [
        ("a program beside the folder", format!("../{tool}"), None),
        ("a program left to PATH", "python".to_owned(), None),
        ("another hash", "tool".to_owned(), Some(wrong.as_str())),
    ] {
        let refused = start(program, hash);
        assert!(matches!(refused, Err(DownloadError::Refused(_))), "{case}");
    }

    let symbols = ["XYZ".to_owned()];
    let mut desk = crate::replay_source::Providers::default();
    let markets = [("replay-rules", "replay-rules", symbols.as_slice())];
    desk.serve("replay-rules", markets.into_iter(), &Default::default());
    // Not configured as installed and on: nothing downloads it.
    assert!(!desk.offers("XYZ"));
    assert_eq!(desk.source("XYZ", None).provider(), "");
    crate::plugin::configure_installed_plugins([(manifest("tool".to_owned()), folder.clone())]);
    assert_eq!(desk.source("XYZ", None).provider(), "replay-rules");
    crate::plugin::configure_installed_plugins([]);
}

#[test]
fn a_day_outside_the_replay_folder_is_a_failed_download() {
    let scratch = crate::scratch::ScratchDir::new("replay_tape_outside");
    let out = scratch.path().join("replay");
    std::fs::create_dir_all(&out).expect("folder");
    std::fs::write(out.join("day.csv"), "x").expect("inside");
    std::fs::write(scratch.path().join("other.csv"), "x").expect("outside");
    for (case, tape, kept) in [
        ("inside", out.join("day.csv"), true),
        ("beside the folder", out.join("..").join("other.csv"), false),
        ("never written", out.join("none.csv"), false),
        ("the folder itself", out.clone(), false),
    ] {
        let done = ReplayAnswer::Done { tape };
        let told = trusted(done.clone(), "a source", &out);
        assert_eq!(told == done, kept, "{case}");
        assert!(
            kept || matches!(told, ReplayAnswer::Failed { .. }),
            "{case}"
        );
    }
}
