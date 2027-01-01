use super::*;

/// A throwaway directory tree, cleaned up when the test ends. The
/// `PathBuf` beside the scratch directory is the same path, kept owned
/// because `resolve_script` takes a `&[PathBuf]`.
struct TempTree(crate::scratch::ScratchDir, PathBuf);

impl TempTree {
    fn new(tag: &str) -> Self {
        // The process id alone let a reused pid hand this tree to a later
        // run; `ScratchDir` carries a run token no other run can produce
        // and removes itself, which is what this type wanted all along.
        let scratch = crate::scratch::ScratchDir::new(tag);
        let path = scratch.path().to_path_buf();
        Self(scratch, path)
    }

    fn file(&self, relative: &str) -> PathBuf {
        let path = self.0.join(relative);
        std::fs::create_dir_all(path.parent().expect("parent")).expect("create dirs");
        std::fs::write(&path, b"# bridge").expect("write file");
        path
    }
}

#[test]
fn the_script_is_found_in_the_working_directory() {
    let tree = TempTree::new("cwd");
    let script = tree.file("plugins/metatrader/bridge/quantick_bridge.py");
    assert_eq!(
        resolve_script(
            "plugins/metatrader/bridge/quantick_bridge.py",
            std::slice::from_ref(&tree.1)
        ),
        Some(script)
    );
}

#[test]
fn the_script_is_found_from_a_binary_deep_in_target() {
    // The case a double-clicked build hits: the executable sits three
    // levels below the folder that ships the bridge.
    let tree = TempTree::new("target");
    let script = tree.file("plugins/metatrader/bridge/quantick_bridge.py");
    std::fs::create_dir_all(tree.0.join("target/release")).expect("create target");
    let exe_dir = tree.0.join("target/release");
    assert_eq!(
        resolve_script("plugins/metatrader/bridge/quantick_bridge.py", &[exe_dir]),
        Some(script)
    );
}

#[test]
fn the_script_beside_the_executable_wins_and_the_old_order_follows() {
    const SCRIPT: &str = "plugins/metatrader/bridge/quantick_bridge.py";
    let tree = TempTree::new("order");
    let started_from = tree.file(&format!("started/{SCRIPT}"));
    let checkout = tree.file(&format!("checkout/{SCRIPT}"));
    let shipped = tree.file(&format!("installed/{SCRIPT}"));
    let built = tree.0.join("checkout/target/release");
    std::fs::create_dir_all(&built).expect("create target");
    let installed = tree.0.join("installed");
    let cwd = tree.0.join("started/sub");
    let empty = tree.0.join("a/b/c/d");
    for (row, exe_dir, cwd, found) in [
        ("installed copy", &installed, &cwd, &shipped),
        // Nothing beside the build: the working directory's ancestors still
        // come before the build's own.
        ("build, other folder", &built, &cwd, &started_from),
        ("build, no script there", &built, &empty, &checkout),
    ] {
        let roots = [cwd.clone(), exe_dir.clone()];
        assert_eq!(
            resolve_relative(Path::new(SCRIPT), None, Some(exe_dir.as_path()), &roots).as_ref(),
            Some(found),
            "{row}"
        );
    }
}

#[test]
fn a_saved_old_script_path_finds_the_moved_script() {
    let tree = TempTree::new("moved");
    for name in ["quantick_bridge.py", "quantick_bridge_exec.py"] {
        let new = tree.file(&format!("app/plugins/metatrader/bridge/{name}"));
        let root = [tree.0.join("app")];
        let absolute = tree.0.join("app/bridge/mt5").join(name);
        for written in [
            format!("bridge/mt5/{name}"),
            format!("bridge\\mt5\\{name}"),
            absolute.to_string_lossy().into_owned(),
        ] {
            let found = resolve_script(&written, &root);
            assert_eq!(found.as_ref(), Some(&new), "{written}");
        }
    }
}

#[test]
fn an_old_script_still_there_wins_except_beside_the_executable() {
    const OLD: &str = "bridge/mt5/quantick_bridge_exec.py";
    const NEW: &str = "plugins/metatrader/bridge/quantick_bridge_exec.py";
    let tree = TempTree::new("leftover");
    let (left, shipped) = (
        tree.file(&format!("app/{OLD}")),
        tree.file(&format!("app/{NEW}")),
    );
    let app = tree.0.join("app");
    let elsewhere = tree.0.join("a/b/c/d");
    let moved = moved_script(OLD);
    for (row, exe_dir, root, found) in [
        ("an update over an old install", &app, &app, &shipped),
        ("the trader's own folder", &elsewhere, &app, &left),
    ] {
        let roots = std::slice::from_ref(root);
        assert_eq!(
            resolve_relative(Path::new(OLD), moved.as_deref(), Some(exe_dir), roots).as_ref(),
            Some(found),
            "{row}"
        );
    }
    let absolute = left.to_string_lossy();
    assert_eq!(
        resolve_script(&absolute, &[]),
        Some(left.clone()),
        "as written"
    );
}

#[test]
fn a_script_that_is_nowhere_is_reported_as_missing() {
    let tree = TempTree::new("missing");
    assert_eq!(
        resolve_script(
            "plugins/metatrader/bridge/quantick_bridge.py",
            std::slice::from_ref(&tree.1)
        ),
        None
    );
}

#[test]
fn an_absolute_path_is_taken_as_written() {
    let tree = TempTree::new("absolute");
    let script = tree.file("elsewhere/bridge.py");
    // Found without consulting any root...
    assert_eq!(
        resolve_script(&script.to_string_lossy(), &[]),
        Some(script.clone())
    );
    // ...and a wrong absolute path is a miss, not a search elsewhere.
    let wrong = tree.0.join("elsewhere/absent.py");
    assert_eq!(
        resolve_script(&wrong.to_string_lossy(), std::slice::from_ref(&tree.1)),
        None
    );
}

#[test]
fn a_directory_never_passes_for_a_script() {
    let tree = TempTree::new("dir");
    std::fs::create_dir_all(tree.0.join("plugins/metatrader/bridge")).expect("create dirs");
    assert_eq!(
        resolve_script("plugins/metatrader/bridge", std::slice::from_ref(&tree.1)),
        None
    );
}

#[test]
fn only_the_default_interpreter_gets_alternatives() {
    assert_eq!(interpreter_candidates("python"), ["python", "py"]);
    // A configured command is an instruction, not a starting point.
    assert_eq!(interpreter_candidates("python3.12"), ["python3.12"]);
    assert_eq!(interpreter_candidates("py"), ["py"]);
}

/// Windows ships a `python.exe` that starts, points at the Microsoft Store and
/// exits: that is no Python, and the next candidate gets its turn. Every other
/// exit belongs to a real interpreter and is reported as before.
#[test]
fn a_program_with_no_python_behind_it_is_told_from_a_bridge_that_exited() {
    for (row, program, code, absent) in [
        ("the Store stub", "python", Some(9009), true),
        ("the Store stub's other name", "python3", Some(9009), true),
        ("the launcher with nothing to launch", "py", Some(103), true),
        ("the bridge refusing its setup", "python", Some(2), false),
        ("a Python traceback", "python", Some(1), false),
        ("a clean exit", "py", Some(0), false),
        ("killed, no code", "python", None, false),
        (
            "the launcher's code from Python",
            "python",
            Some(103),
            false,
        ),
        ("a configured wrapper", "my_bridge.cmd", Some(9009), false),
    ] {
        assert_eq!(no_python_behind(program, code), absent, "{row}");
    }
}

#[test]
fn the_search_roots_are_real_directories_without_duplicates() {
    let roots = default_search_roots();
    assert!(!roots.is_empty(), "at least the working directory");
    let mut unique = roots.clone();
    unique.dedup();
    assert_eq!(unique.len(), roots.len(), "no root is searched twice");
}

#[tokio::test]
async fn a_fatal_bridge_line_becomes_an_actionable_notice() {
    let (tx, mut rx) = mpsc::channel(4);
    let produced = forward_bridge_line(
        r#"{"event_code":"BRIDGE_TERMINAL_ATTACH_FAILED","mt5_error":"(-10005)"}"#,
        "WINQ26",
        &tx,
        &NoticeLatch::default(),
    )
    .await;
    let shown = rx.recv().await;
    assert_eq!(produced, shown, "a fatal line needs the user");
    let Some(FeedNotice::Attention {
        headline,
        next_step,
        ..
    }) = shown
    else {
        panic!("expected an attention notice");
    };
    assert!(headline.contains("MetaTrader 5"), "headline: {headline}");
    assert!(!next_step.is_empty(), "an attention always says what to do");
}

#[tokio::test]
async fn a_survivable_warning_does_not_excuse_a_later_crash() {
    // The DOM warning needs the user and the bridge keeps running. If it
    // counted as "explained", a bridge that later died in silence would
    // take the chart down without a word — the exact hole this closes.
    let (tx, mut rx) = mpsc::channel(4);
    let explains = forward_bridge_line(
        r#"{"event_code":"BRIDGE_BOOK_SUBSCRIBE_FAILED","symbol":"WDO$"}"#,
        "WDO$",
        &tx,
        &NoticeLatch::default(),
    )
    .await;
    assert_eq!(explains, None, "it needs the user, but explains no exit");
    // It still reaches the chart: the heatmap will be empty and the user
    // is told why.
    assert!(matches!(
        rx.recv().await,
        Some(FeedNotice::Attention { .. })
    ));

    // A fatal one does explain the exit that follows it.
    assert!(
        forward_bridge_line(
            r#"{"event_code":"BRIDGE_SYMBOL_NOT_FOUND","symbol":"WINZ99"}"#,
            "WINZ99",
            &tx,
            &NoticeLatch::default()
        )
        .await
        .is_some()
    );
}

#[tokio::test]
async fn an_unlisted_contract_reaches_the_tab_as_data() {
    let (tx, mut rx) = mpsc::channel(4);
    forward_bridge_line(
        r#"{"event_code":"BRIDGE_SYMBOL_NOT_FOUND","symbol":"WINV26"}"#,
        "WINV26",
        &tx,
        &NoticeLatch::default(),
    )
    .await;
    let notice = rx.recv().await.expect("a notice");
    assert_eq!(notice.unlisted_symbol(), Some("WINV26"));

    // Any other attention names no contract to roll from.
    forward_bridge_line(
        r#"{"event_code":"BRIDGE_SYMBOL_SELECT_FAILED","symbol":"WINV26"}"#,
        "WINV26",
        &tx,
        &NoticeLatch::default(),
    )
    .await;
    let notice = rx.recv().await.expect("a notice");
    assert!(matches!(notice, FeedNotice::Attention { .. }));
    assert_eq!(notice.unlisted_symbol(), None);
}

#[tokio::test]
async fn progress_lines_do_not_count_as_an_explanation() {
    let (tx, mut rx) = mpsc::channel(4);
    let produced = forward_bridge_line(
        r#"{"event_code":"BRIDGE_STARTING"}"#,
        "WINQ26",
        &tx,
        &NoticeLatch::default(),
    )
    .await;
    assert_eq!(produced, None, "progress is not the reason a bridge died");
    assert!(matches!(rx.recv().await, Some(FeedNotice::Working { .. })));
}

#[test]
fn a_bridge_that_explained_itself_is_not_talked_over() {
    // The reason is already on screen; replacing "MetaTrader does not list
    // WINZ99" with "it stopped without saying why" would lose it.
    assert_eq!(exit_notice(true, Some(2)), None);
    assert_eq!(exit_notice(true, None), None);
}

#[test]
fn a_silent_exit_still_gets_a_reason_and_a_step() {
    let Some(FeedNotice::Attention {
        headline,
        next_step,
        ..
    }) = exit_notice(false, Some(9))
    else {
        panic!("a silent exit must still say something");
    };
    assert!(headline.contains("stopped"), "headline: {headline}");
    assert!(
        next_step.contains("code 9"),
        "the code is evidence: {next_step}"
    );
    assert!(next_step.contains("MetaTrader 5"), "step: {next_step}");

    // Killed by a signal: no code to quote, same instruction.
    let Some(FeedNotice::Attention { next_step, .. }) = exit_notice(false, None) else {
        panic!("a signalled exit must still say something");
    };
    assert!(!next_step.contains("code"), "nothing to quote: {next_step}");
    assert!(next_step.contains("MetaTrader 5"), "step: {next_step}");
}

fn words(line: &str) -> Vec<String> {
    line.split_whitespace().map(str::to_owned).collect()
}

#[test]
fn a_bridge_command_splits_into_flags_script_and_arguments() {
    for (line, flags, script, rest) in [
        ("a/b.py", "", "a/b.py", ""),
        (
            "C:/a/b.py --verbose -3 x",
            "",
            "C:/a/b.py",
            "--verbose -3 x",
        ),
        ("-3 b.py", "-3", "b.py", ""),
        ("-3.12-64 -u -B b.py --x", "-3.12-64 -u -B", "b.py", "--x"),
        (
            "-V:Astral/CPython3.12 b.py",
            "-V:Astral/CPython3.12",
            "b.py",
            "",
        ),
        ("-X dev -W ignore b.py", "-X dev -W ignore", "b.py", ""),
        ("-uX dev b.py", "-uX dev", "b.py", ""),
        ("-Xdev -Wignore b.py", "-Xdev -Wignore", "b.py", ""),
        (
            "--check-hash-based-pycs never b.py",
            "--check-hash-based-pycs never",
            "b.py",
            "",
        ),
    ] {
        assert_eq!(
            split_bridge_arguments(&words(line)),
            Some((&*words(flags), script, &*words(rest))),
            "{line}"
        );
    }
    for line in [
        "",
        "-3",
        "-X dev",
        "-W",
        "-m bridge b.py",
        "-Im bridge b.py",
        "-c code b.py",
        "-ccode b.py",
        "- b.py",
        "-- b.py",
        "--unknown value b.py",
    ] {
        assert_eq!(split_bridge_arguments(&words(line)), None, "{line}");
    }
}

/// Supervision with no bridge and no clock cache, for `settings`.
fn supervision(settings: &MetaTraderSettings, notices: mpsc::Sender<FeedNotice>) -> Supervision {
    Supervision {
        symbol: "WINQ26".to_string(),
        endpoint: settings.endpoint_for("WINQ26"),
        clock_cache_dir: None,
        connected: Arc::new(AtomicBool::new(false)),
        notices,
        latch: Arc::new(NoticeLatch::default()),
    }
}

fn settings_running(command: Vec<String>) -> MetaTraderSettings {
    MetaTraderSettings {
        listen_addr: "127.0.0.1:9100".to_string(),
        bridge_autostart: true,
        bridge_command: command,
        ..MetaTraderSettings::default()
    }
}

#[tokio::test]
async fn the_launch_puts_the_flags_before_the_resolved_script() {
    let tree = TempTree::new("launch");
    let absolute = tree.file("bridge.py").to_string_lossy().into_owned();
    // Any file of this crate stands in for a script found from the working
    // directory.
    let relative = "src/mt5_bridge.rs";
    let found = resolve_script(relative, &default_search_roots())
        .expect("tests run in the crate's folder")
        .to_string_lossy()
        .into_owned();
    for (program, flags, script, resolved, rest) in [
        ("python", "", relative, &found, ""),
        ("python", "", &*absolute, &absolute, "--verbose"),
        ("py", "-3", relative, &found, ""),
        ("py", "-3 -X dev", &*absolute, &absolute, "--verbose"),
    ] {
        let line = |script: &str| {
            let mut line = words(flags);
            line.push(script.to_owned());
            line.extend(words(rest));
            line
        };
        let mut command = vec![program.to_owned()];
        command.extend(line(script));
        let row = command.join(" ");
        let settings = settings_running(command);
        let (tx, _rx) = mpsc::channel(4);
        let sup = supervision(&settings, tx);
        let launcher = BridgeLauncher::prepare(&settings, &sup)
            .await
            .unwrap_or_else(|| panic!("{row}: a launch"));
        assert_eq!(launcher.candidates[0], program, "{row}");
        let built = launcher.command(program);
        assert_eq!(built.as_std().get_program(), program, "{row}");
        let mut expected = line(resolved);
        expected.extend(words("--symbol WINQ26 --host 127.0.0.1 --port 9100"));
        let args: Vec<_> = built
            .as_std()
            .get_args()
            .map(|arg| arg.to_string_lossy())
            .collect();
        assert_eq!(args, expected, "{row}");
    }
}

#[tokio::test]
async fn a_command_that_names_no_script_is_refused() {
    let settings = settings_running(words("python -m bridge"));
    let (tx, mut rx) = mpsc::channel(4);
    let sup = supervision(&settings, tx);
    assert!(BridgeLauncher::prepare(&settings, &sup).await.is_none());
    let notice = rx.try_recv().ok();
    assert_eq!(sup.latch.held(), notice, "it stays up");
    let Some(FeedNotice::Attention { headline, .. }) = notice else {
        panic!("expected an attention notice");
    };
    assert_eq!(headline, "The MetaTrader bridge command names no script");
}

#[tokio::test]
async fn a_missing_script_is_reported_before_anything_is_launched() {
    // The setup failure that needs no Python, no terminal and no port: the
    // supervisor must name what it looked for and stop, rather than spend
    // five attempts spawning an interpreter against a path that is not
    // there.
    let tree = TempTree::new("supervised-missing");
    let absolute = tree.0.join("quantick_bridge.py");
    let nowhere = "definitely/not/here/quantick_bridge.py";
    for (row, start, script, searched) in [
        ("relative", "python", nowhere, true),
        ("after a flag", "py -3", nowhere, true),
        ("absolute", "python", &*absolute.to_string_lossy(), false),
    ] {
        let (tx, mut rx) = mpsc::channel(4);
        let mut command = words(start);
        command.push(script.to_owned());
        let settings = settings_running(command);
        let sup = supervision(&settings, tx);
        let latch = Arc::clone(&sup.latch);
        supervise(settings, sup).await;

        let notice = rx.recv().await;
        assert_eq!(latch.held(), notice, "{row}: it stays up");
        assert_eq!(latch.repeat_when_waiting(), notice, "{row}");
        assert_eq!(rx.recv().await, None, "{row}: said once, nothing launched");
        let Some(FeedNotice::Attention {
            headline,
            next_step,
            ..
        }) = notice
        else {
            panic!("{row}: expected an attention notice");
        };
        assert_eq!(headline, "The MetaTrader bridge script was not found");
        for part in [
            &*format!("Looked for {script}"),
            "plugins/metatrader/bridge beside the app",
            "press Reconnect,",
            "restart quantick.",
        ] {
            assert!(next_step.contains(part), "{row}: {next_step}");
        }
        assert_eq!(next_step.contains("in and above"), searched, "{row}");
    }
}

/// A closed terminal is said once by the bridge, and then the session
/// drops, the feed says "reconnecting" and a fresh bridge says
/// "starting" — each true, each burying the line the trader can act on.
/// It stays the notice until a session connects again.
#[tokio::test]
async fn a_terminal_that_is_down_stays_the_notice_until_a_session_connects() {
    let (tx, mut rx) = mpsc::channel(4);
    let latch = NoticeLatch::default();
    assert!(
        forward_bridge_line(
            r#"{"event_code":"BRIDGE_TERMINAL_LOST","symbol":"WINZ26"}"#,
            "WINZ26",
            &tx,
            &latch,
        )
        .await
        .is_some()
    );
    let down = rx.recv().await.expect("the bridge's own report");
    assert_eq!(down, terminal_not_running());
    assert_eq!(latch.held(), Some(terminal_not_running()));
    assert_eq!(latch.repeat_when_waiting(), None, "a give-up may be newer");
    assert_eq!(latch.attentions(), 1, "an attention was raised");

    let lost = FeedNotice::reconnecting("the MetaTrader bridge disconnected — reconnecting");
    assert_eq!(
        latch.admit(lost.clone()),
        [lost, terminal_not_running()],
        "the transport moves, and the notice is put back"
    );
    for quiet in [
        FeedNotice::working("starting the MetaTrader bridge"),
        FeedNotice::working("waiting for the MetaTrader bridge to connect"),
        FeedNotice::Clear,
    ] {
        assert_eq!(latch.admit(quiet), [], "nothing papers over it");
    }

    assert_eq!(latch.admit(FeedNotice::Connected), [FeedNotice::Connected]);
    assert_eq!(latch.held(), None, "a session connects only once attached");
    let starting = FeedNotice::working("starting the MetaTrader bridge");
    assert_eq!(latch.admit(starting.clone()), [starting]);
}

/// The tab keeps only the newest notice, and the give-up is the last one: it
/// has to carry the reason and the fix the attempts reported, name the button
/// that is on screen, and not claim a retry nobody makes any more.
#[tokio::test]
async fn the_give_up_repeats_the_last_cause_and_its_step() {
    let (tx, mut rx) = mpsc::channel(4);
    let latch = NoticeLatch::default();
    let say = |line: &'static str| forward_bridge_line(line, "WINV26", &tx, &latch);
    let no_package = say(r#"{"event_code":"BRIDGE_NO_MT5_PACKAGE"}"#).await;
    let terminal = say(r#"{"event_code":"BRIDGE_TERMINAL_ATTACH_FAILED"}"#).await;
    while rx.try_recv().is_ok() {}
    for (row, cause, reason, fix) in [
        (
            "missing package",
            no_package,
            "The MetaTrader 5 Python package is missing",
            "pip install MetaTrader5",
        ),
        (
            "closed terminal",
            terminal,
            TERMINAL_NOT_RUNNING,
            TERMINAL_NOT_RUNNING_GAVE_UP_STEP,
        ),
        (
            "a silent exit",
            exit_notice(false, Some(1)),
            "the MetaTrader bridge stopped",
            "Check that MetaTrader 5 is running and logged in.",
        ),
        (
            "no cause on record",
            None,
            "the MetaTrader bridge would not stay running",
            SETUP_GUIDE_STEP,
        ),
    ] {
        let FeedNotice::Attention {
            headline,
            next_step,
            ..
        } = gave_up(cause, None)
        else {
            panic!("{row}: a give-up needs the user");
        };
        assert_eq!(headline, reason, "{row}");
        assert!(next_step.ends_with(fix), "{row}: {next_step}");
        assert!(next_step.contains("press Reconnect."), "{row}: {next_step}");
        assert!(next_step.contains("stopped retrying"), "{row}: {next_step}");
        assert!(!next_step.contains("keeps retrying"), "{row}: {next_step}");
    }
}

/// Only the give-up that follows the bridge's own NOT_FOUND names the
/// contract; any other attention, a new attempt or a connect drops it.
#[tokio::test]
async fn only_the_give_up_after_an_unlisted_contract_names_it() {
    let (tx, mut rx) = mpsc::channel(4);
    let latch = NoticeLatch::default();
    let say = |line: &'static str| forward_bridge_line(line, "WINV26", &tx, &latch);
    let cause = say(r#"{"event_code":"BRIDGE_SYMBOL_NOT_FOUND","symbol":"WINV26"}"#).await;
    let notice = gave_up(cause, latch.unlisted());
    assert_eq!(notice.unlisted_symbol(), Some("WINV26"));
    let cause = say(r#"{"event_code":"BRIDGE_SYMBOL_SELECT_FAILED","symbol":"WINV26"}"#).await;
    let notice = gave_up(cause, latch.unlisted());
    assert_eq!(notice.unlisted_symbol(), None);
    say(r#"{"event_code":"BRIDGE_SYMBOL_NOT_FOUND","symbol":"WINV26"}"#).await;
    latch.set_unlisted(None);
    assert_eq!(latch.unlisted(), None, "a fresh attempt starts clean");
    say(r#"{"event_code":"BRIDGE_SYMBOL_NOT_FOUND","symbol":"WINV26"}"#).await;
    latch.admit(FeedNotice::Connected);
    assert_eq!(latch.unlisted(), None, "a session that connects ends it");
    while rx.try_recv().is_ok() {}
}

#[tokio::test]
async fn unrecognized_output_is_logged_but_says_nothing_to_the_user() {
    let (tx, mut rx) = mpsc::channel(4);
    for line in ["", "   ", "Traceback (most recent call last):", "{}"] {
        assert!(
            forward_bridge_line(line, "WINQ26", &tx, &NoticeLatch::default())
                .await
                .is_none(),
            "line: {line}"
        );
    }
    assert!(
        rx.try_recv().is_err(),
        "noise must not reach the chart as a notice"
    );
}
