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
    assert!(Path::new(script).ends_with("plugins/metatrader/tools/export_session.py"));
    let dir = (first.get_envs()).find(|(key, _)| *key == "QUANTICK_PLUGIN_DATA_DIR");
    assert_eq!(
        dir.and_then(|(_, value)| value),
        Some("/docs/Quantick".as_ref())
    );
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
            looked_for: "plugins/metatrader/tools/export_session.py".to_string()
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

/// What [`stand_in_process`] is to do; unset, it is a test that does nothing.
const ROLE: &str = "QUANTICK_TEST_STAND_IN";

/// A provider's command that behaves badly: this test binary, run as it.
#[test]
fn stand_in_process() {
    let Ok(role) = std::env::var(ROLE) else {
        return;
    };
    if role != "silent" {
        eprintln!("\n{{\"replay\":\"days\",\"symbol\":\"X\",\"days\":[]}}");
    }
    let mark = role.strip_prefix("cleans ");
    let nap = if mark.is_some() { 1 } else { 60 };
    std::thread::sleep(Duration::from_secs(nap));
    if let Some(mark) = mark {
        std::fs::write(mark, "").expect("the stand-in cleans up");
    }
}

fn stand_in(role: &str) -> Command {
    let mut command = Command::new(std::env::current_exe().expect("the test binary"));
    command.args(["stand_in_process", "--nocapture"]);
    command.env(ROLE, role);
    command
}

/// Closing stderr is not leaving: the wait for the exit still hears Cancel.
#[test]
fn the_wait_for_an_exit_hears_cancel() {
    let mut command = stand_in("silent");
    command.stdout(Stdio::null()).stderr(Stdio::null());
    let mut child = command.spawn().expect("launches");
    let cancelled = Arc::new(AtomicBool::new(false));
    let job = Arc::clone(&cancelled);
    let asked = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(300));
        job.store(true, Ordering::Relaxed);
        job
    });
    let started = Instant::now();
    leave(&mut child, &cancelled, None).expect("the command is waited on");
    assert!(started.elapsed() < Duration::from_secs(30));
    asked.join().expect("the job outlives the wait");
}

/// A command gets a grace to leave once it has answered, or once its job is
/// dropped, and no more.
#[test]
fn a_command_nothing_more_is_awaited_of_is_stopped_after_a_grace() {
    let scratch = crate::scratch::ScratchDir::new("replay_grace");
    let mark = scratch.path().join("cleaned");
    let cleans = format!("cleans {}", mark.display());
    for (case, role, dropped) in [
        ("answered, then hangs", "hangs", false),
        ("answered, then cleans up", cleans.as_str(), false),
        ("its job dropped while it says nothing", "silent", true),
    ] {
        let (tx, rx) = std::sync::mpsc::channel();
        let cancelled = Arc::new(AtomicBool::new(false));
        let job = (!dropped).then(|| Arc::clone(&cancelled));
        let started = Instant::now();
        pump(vec![stand_in(role)], case, scratch.path(), &tx, &cancelled);
        assert!(started.elapsed() < Duration::from_secs(30), "{case}");
        drop((tx, job));
        let failed = rx
            .iter()
            .any(|one| matches!(one, ReplayAnswer::Failed { .. }));
        assert!(dropped || !failed, "{case}: stopping it is not a failure");
    }
    assert!(mark.is_file(), "a healthy command finished its cleanup");
}

/// An installed plugin's command is started only as its live program is.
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
