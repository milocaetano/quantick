use super::*;
use crate::graph::covers;
use crate::scratch_dir::ScratchDir;

/// A scratch workspace holding one source file in one headless crate.
fn workspace(test: &str, file: &str, source: &str) -> ScratchDir {
    let root = ScratchDir::new(test);
    let path = root.join(file);
    fs::create_dir_all(path.parent().expect("the file has a directory"))
        .expect("scratch dirs are creatable");
    fs::write(&path, source).expect("the source is writable");
    root
}

fn lines(findings: &[Finding]) -> Vec<&str> {
    findings.iter().map(|f| f.line.as_str()).collect()
}

#[test]
fn a_clock_read_in_a_headless_crate_is_a_finding_that_names_the_rule() {
    let root = workspace(
        "headless-clock",
        "crates/sim/src/fill.rs",
        "fn fill() {\n    let t = std::time::SystemTime::now();\n}\n",
    );
    let findings = check(root.path());
    assert_eq!(findings.len(), 1, "one clock read: {:#?}", lines(&findings));
    assert_eq!(
        findings[0].line,
        format!(
            "crates/sim/src/fill.rs:2: reaches `SystemTime::now` — the wall clock in a crate \
                 the headless rule names — {RULE}"
        ),
        "the finding names the file, the line, the identifier and the rule"
    );
}

/// The five other clauses of the sentence, each on its own line, so a
/// needle that stops matching is a named failure rather than a quiet one.
#[test]
fn every_forbidden_identifier_is_found() {
    let source = "\
use tokio::runtime;
async fn go() {}
fn t() { std::thread::spawn(|| {}); }
fn t2() { let _ = std::thread::Builder::new(); }
fn t3() { std::thread::scope(|_| {}); }
fn t4() { std::thread::sleep(std::time::Duration::ZERO); }
fn u() { let a = std::time::Instant::now(); }
fn v() { let b = std::time::SystemTime::now(); }
fn w(c: egui::Color32) {}
fn x(d: eframe::Frame) {}
fn y() { let e = std::collections::HashMap::new(); }
fn z() { let f = std::collections::HashSet::new(); }
";
    let root = workspace("headless-all", "crates/engine/src/lib.rs", source);
    let findings = check(root.path());
    let found = lines(&findings);
    assert_eq!(
        found.len(),
        FORBIDDEN.len(),
        "one per forbidden identifier: {found:#?}"
    );
    for forbidden in FORBIDDEN {
        assert!(
            found
                .iter()
                .any(|line| line.contains(&format!("reaches `{}`", forbidden.name))),
            "`{}` was not found: {found:#?}",
            forbidden.name
        );
    }
}

/// A thread spawned through an imported `thread` is the same call as one
/// spelled in full, and both are hits. Matching the call rather than one
/// way of writing it is the rule this guard shares with `scratch`.
#[test]
fn a_shortened_spelling_is_the_same_hit() {
    let root = workspace(
        "headless-spelling",
        "crates/trading/src/lib.rs",
        "use std::thread;\nfn go() { thread::spawn(|| {}); }\n",
    );
    let findings = check(root.path());
    assert_eq!(findings.len(), 1, "{:#?}", lines(&findings));
    assert!(findings[0].line.contains("crates/trading/src/lib.rs:2"));
}

/// The false positive that made a substring scan unusable: `pine` refuses
/// `timeframe.*` and says so in prose and in error text on many lines.
#[test]
fn a_word_that_merely_contains_a_needle_is_not_a_hit() {
    let root = workspace(
        "headless-timeframe",
        "crates/pine/src/error.rs",
        "const M: &str = \"timeframe.* is not supported: bars are not on a clock\";\n\
             fn f() -> &'static str { \"no timeframes here\" }\n",
    );
    assert_eq!(check(root.path()), Vec::new());
}

/// A kebab-case name is one token; a minus with a space or a sign is not.
#[test]
fn a_hyphen_joins_only_two_word_characters() {
    assert_eq!(identifiers("\"crates/ui-egui\""), ["crates", "ui-egui"]);
    assert_eq!(identifiers("a - egui"), ["a", "egui"]);
    assert_eq!(identifiers("-egui"), ["egui"]);
    assert_eq!(identifiers("a--egui"), ["a", "egui"]);
    assert_eq!(identifiers("egui-"), ["egui"]);
}

/// Documentation stays free to name what the rule forbids.
#[test]
fn a_forbidden_identifier_inside_a_comment_is_not_a_hit() {
    let root = workspace(
        "headless-comment",
        "crates/indicators/src/output.rs",
        "//! Nothing here depends on egui, a runtime or Instant::now.\n\
             /// A color, UI-toolkit-agnostic (this crate never depends on egui).\n\
             fn c() -> u32 { 0 } // no HashMap either\n",
    );
    assert_eq!(check(root.path()), Vec::new());
}

/// A char literal holding a quote must not leave the scanner believing it
/// is inside a string: the `//` after it would stop being stripped, and
/// the comment would be scanned as code. Eight lines in the headless
/// crates carry one today.
#[test]
fn a_char_literal_holding_a_quote_does_not_desync_the_scanner() {
    let root = workspace(
        "headless-char-literal",
        "crates/control/src/canonical.rs",
        "fn w(o: &mut String) { o.push('\"'); } // no Instant::now here\n\
             fn b(c: u8) -> bool { c == b'\"' } // nor egui\n",
    );
    assert_eq!(check(root.path()), Vec::new());
}

/// The converse: a lifetime is not a char literal and must not be
/// swallowed, or the same desync arrives wearing the other hat.
#[test]
fn a_lifetime_is_not_read_as_a_char_literal() {
    let root = workspace(
        "headless-lifetime",
        "crates/engine/src/lib.rs",
        "fn f<'a>(s: &'a str) -> &'a str { let t = Instant::now(); s }\n",
    );
    let findings = check(root.path());
    assert_eq!(findings.len(), 1, "{:#?}", lines(&findings));
    assert!(findings[0].line.contains("Instant::now"));
}

/// A `//` inside a string literal must not blind the scan to the rest of
/// the line: that would be an under-report, the one direction a guard may
/// not be wrong in.
#[test]
fn a_slash_pair_inside_a_string_does_not_hide_the_rest_of_the_line() {
    let root = workspace(
        "headless-url",
        "crates/control/src/lib.rs",
        "fn f() { let u = \"https://example.test\"; let t = Instant::now(); }\n",
    );
    let findings = check(root.path());
    assert_eq!(findings.len(), 1, "{:#?}", lines(&findings));
    assert!(findings[0].line.contains("Instant::now"));
}

/// Test code is not what the rule forbids: it never ships. The bench
/// harness and the test shorthand that stand in for a caller's argument
/// are exactly the shape `orderflow` carries today.
#[test]
fn a_clock_read_inside_a_test_module_is_not_a_hit() {
    let root = workspace(
        "headless-test-module",
        "crates/orderflow/src/engine.rs",
        "fn project_at(now: Instant) {}\n\
             \n\
             #[cfg(test)]\n\
             mod tests {\n\
             fn project() { project_at(Instant::now()); }\n\
             }\n",
    );
    assert_eq!(check(root.path()), Vec::new());
}

/// The line number is the file's own, not the production slice's — an
/// author sent to the wrong line looks in the wrong place.
#[test]
fn the_line_number_survives_a_test_module_in_the_middle() {
    let root = workspace(
        "headless-line-number",
        "crates/replay/src/lib.rs",
        "fn a() {}\n\
             #[cfg(test)]\n\
             mod early {\n\
             fn b() {}\n\
             }\n\
             fn c() { let t = Instant::now(); }\n",
    );
    let findings = check(root.path());
    assert_eq!(findings.len(), 1, "{:#?}", lines(&findings));
    assert!(
        findings[0].line.starts_with("crates/replay/src/lib.rs:6:"),
        "the sixth line of the file: {}",
        findings[0].line
    );
}

/// A signed entry silences its own hit and nothing else.
#[test]
fn a_signed_entry_silences_exactly_its_own_hit() {
    let root = workspace(
        "headless-allowed",
        "crates/replay/src/scratch.rs",
        "fn dir() { let n = std::time::SystemTime::now(); }\n",
    );
    fs::create_dir_all(root.join("crates/guards")).expect("scratch dirs are creatable");
    crate::guard_manifest::write_section(
        root.path(),
        ALLOWLIST_FILE,
        ALLOWLIST_SECTION,
        "# a comment\ncrates/replay/src/scratch.rs SystemTime::now test-only helper; seeds a \
             directory name, never a result\n",
    )
    .expect("the allowlist is writable");
    assert_eq!(check(root.path()), Vec::new());

    // The same signature does not cover a different file.
    fs::write(
        root.join("crates/replay/src/other.rs"),
        "fn dir() { let n = std::time::SystemTime::now(); }\n",
    )
    .expect("the source is writable");
    let findings = check(root.path());
    assert_eq!(findings.len(), 1, "{:#?}", lines(&findings));
    assert!(
        findings[0]
            .line
            .starts_with("crates/replay/src/other.rs:1:")
    );
}

#[test]
fn an_entry_that_no_longer_matches_anything_is_itself_a_finding() {
    let root = workspace("headless-stale", "crates/sim/src/lib.rs", "fn a() {}\n");
    fs::create_dir_all(root.join("crates/guards")).expect("scratch dirs are creatable");
    crate::guard_manifest::write_section(
        root.path(),
        ALLOWLIST_FILE,
        ALLOWLIST_SECTION,
        "crates/sim/src/lib.rs Instant::now a reason nobody needs any more\n",
    )
    .expect("the allowlist is writable");
    let findings = check(root.path());
    assert_eq!(findings.len(), 1, "{:#?}", lines(&findings));
    assert!(
        findings[0].line.contains("which no longer reaches it") && findings[0].line.ends_with(RULE),
        "the finding names the stale entry and the rule: {}",
        findings[0].line
    );
}

#[test]
fn an_entry_with_no_reason_is_refused() {
    let root = workspace("headless-unsigned", "crates/sim/src/lib.rs", "fn a() {}\n");
    fs::create_dir_all(root.join("crates/guards")).expect("scratch dirs are creatable");
    crate::guard_manifest::write_section(
        root.path(),
        ALLOWLIST_FILE,
        ALLOWLIST_SECTION,
        "crates/sim/src/lib.rs Instant::now\ncrates/sim/src/lib.rs Elapsed::now a reason\n",
    )
    .expect("the allowlist is writable");
    let findings = check(root.path());
    let found = lines(&findings);
    assert_eq!(found.len(), 2, "{found:#?}");
    assert!(
        found[0].contains("is not `<path> <identifier> <reason>`"),
        "the unsigned line: {}",
        found[0]
    );
    assert!(
        found[1].contains("which this guard does not scan for"),
        "the unknown identifier: {}",
        found[1]
    );
}

/// A missing allowlist is an empty allowlist, not an error: refusing to
/// run without the file would make deleting it the way past the guard.
#[test]
fn a_missing_allowlist_still_reports_the_hits() {
    let root = workspace(
        "headless-no-allowlist",
        "crates/strategy/src/lib.rs",
        "fn a() { let t = Instant::now(); }\n",
    );
    assert_eq!(check(root.path()).len(), 1);
}

#[test]
fn the_hook_reads_headless_sources_and_nothing_else() {
    assert!(in_scope("crates/engine/src/lib.rs"));
    assert!(in_scope("crates/control-local/src/client.rs"));
    // A test module that moved out of its host is still test code, in
    // either spelling the repository uses for one.
    assert!(!in_scope("crates/orderflow/src/projection/tests/mod.rs"));
    assert!(!in_scope("crates/engine/src/tests/bars.rs"));
    assert!(!in_scope("crates/orderflow/src/projection_tests.rs"));
    assert!(!in_scope("crates/engine/src/bars/golden_tests.rs"));
    assert!(!in_scope(
        "crates/orderflow/src/projection/lane_heat/tests.rs"
    ));
    // The window, for its clock and threads only.
    assert!(in_scope("crates/ui-egui/src/app.rs"));
    assert!(!in_scope("crates/ui-egui/src/app_tests.rs"));
    assert!(!in_scope("crates/feed/src/lib.rs"));
    assert!(!in_scope("crates/feed-mt5/src/lib.rs"));
    assert!(!in_scope("crates/backtest/src/main.rs"));
    assert!(!in_scope("crates/mcp/src/link.rs"));
    assert!(!in_scope("crates/engine/tests/golden.rs"));
    assert!(!in_scope("crates/engine/src/notes.md"));
}

/// The hook answers about the file in front of it and never accuses its
/// author of an unrelated stale line elsewhere.
#[test]
fn the_hook_does_not_report_a_stale_entry_for_another_file() {
    let root = workspace(
        "headless-hook-stale",
        "crates/sim/src/lib.rs",
        "fn a() { let t = Instant::now(); }\n",
    );
    fs::create_dir_all(root.join("crates/guards")).expect("scratch dirs are creatable");
    crate::guard_manifest::write_section(
        root.path(),
        ALLOWLIST_FILE,
        ALLOWLIST_SECTION,
        "crates/trading/src/gone.rs Instant::now a file that no longer exists\n",
    )
    .expect("the allowlist is writable");
    let findings = check_file(root.path(), "crates/sim/src/lib.rs");
    assert_eq!(findings.len(), 1, "{:#?}", lines(&findings));
    assert!(findings[0].line.contains("crates/sim/src/lib.rs:1:"));
}

/// The crates named in `CLAUDE.md`'s headless sentence, from the list it
/// opens with `That is` and closes before `, and binds`.
///
/// Read out of the sentence rather than trusted, because the check below
/// runs both ways and a one-way check is what let this guard be written
/// with a hole in it: asserting only that every scanned crate is named
/// leaves a crate *added to the sentence* and forgotten here silently
/// unscanned — unguarded, which looks green and is worse than a failure.
/// That is the same reason `graph`'s `every_crate_is_ranked` exists.
fn crates_the_sentence_names(sentence: &str) -> Vec<String> {
    let list = sentence
        .split_once("That is ")
        .expect("the headless sentence introduces its crate list with `That is`")
        .1
        .split_once(", and binds")
        .expect("the crate list ends before `, and binds`")
        .0;
    list.split('`')
        .skip(1)
        .step_by(2)
        .map(str::to_owned)
        .collect()
}

/// The list of crates is `CLAUDE.md`'s list, in both directions.
#[test]
fn the_scanned_crates_are_the_ones_the_rule_names() {
    let doc = fs::read_to_string(crate::workspace_root().join("CLAUDE.md"))
        .expect("CLAUDE.md is readable");
    let sentence = doc
        .lines()
        .find(|line| line.contains("Everything below") && line.contains("is headless"))
        .expect("CLAUDE.md states the headless rule on one line");
    let named = crates_the_sentence_names(sentence);
    let crates = crate::graph::crate_manifests(&crate::workspace_root());

    for name in HEADLESS_CRATES {
        assert!(
            named.iter().any(|listed| covers(listed, name)),
            "the headless sentence does not name `{name}`, which this guard scans"
        );
    }
    for listed in &named {
        let covered: Vec<&str> = (crates.iter().map(|manifest| manifest.name.as_str()))
            .filter(|krate| covers(listed, krate))
            .collect();
        assert!(
            !covered.is_empty(),
            "`{listed}` names no crate of the workspace"
        );
        for name in covered {
            assert!(
                HEADLESS_CRATES.contains(&name),
                "`{name}` is named by the headless sentence and is not in HEADLESS_CRATES, so                  nothing scans it -- add it there, or take it out of the sentence"
            );
        }
    }
}

/// The repository this crate ships in obeys the rule, with every
/// remaining site signed. Zero from the first commit, and not ratcheted.
#[test]
fn this_workspace_is_headless() {
    assert_eq!(check(&crate::workspace_root()), Vec::new());
}

/// The shell's runtime may own threads, a runtime and the wall clock, and
/// may not reach the UI toolkit: only the toolkit is a finding there, it
/// cites the fence rather than the headless rule, and no allowlist line can
/// sign it.
#[test]
fn the_shell_runtime_may_own_threads_but_never_the_ui_toolkit() {
    let root = workspace(
        "headless-toolkit-free",
        "crates/shell-runtime/src/lib.rs",
        "fn t() { std::thread::spawn(|| {}); }\n\
         fn u() { let a = std::time::Instant::now(); }\n\
         fn v() { let b = std::collections::HashMap::<u8, u8>::new(); }\n\
         fn w(c: egui::Color32) {}\n",
    );
    fs::create_dir_all(root.join("crates/guards")).expect("scratch dirs are creatable");
    crate::guard_manifest::write_section(
        root.path(),
        ALLOWLIST_FILE,
        ALLOWLIST_SECTION,
        "crates/shell-runtime/src/lib.rs egui the window wanted it\n",
    )
    .expect("the allowlist is writable");
    let findings = check(root.path());
    let toolkit: Vec<&Finding> = findings
        .iter()
        .filter(|f| f.remedy == REMEDY_TOOLKIT_FREE)
        .collect();
    assert_eq!(toolkit.len(), 1, "{:#?}", lines(&findings));
    assert_eq!(
        toolkit[0].line,
        format!(
            "crates/shell-runtime/src/lib.rs:4: reaches `egui` — {UI_TOOLKIT} in the shell's \
             runtime — {RULE_TOOLKIT_FREE}"
        )
    );
    assert!(
        findings
            .iter()
            .all(|f| f.remedy == REMEDY_TOOLKIT_FREE || f.remedy == REMEDY_STALE),
        "threads, clocks and maps are the runtime's to own: {:#?}",
        lines(&findings)
    );
    assert_eq!(
        check_file(root.path(), "crates/shell-runtime/src/lib.rs").len(),
        1,
        "the hook agrees, and the allowlist signs nothing here"
    );
}

/// A toolkit crate in the runtime's manifest is a finding in any table and
/// under any spelling that starts from the toolkit's name.
#[test]
fn the_shell_runtime_manifest_may_not_name_the_ui_toolkit() {
    let root = workspace(
        "headless-toolkit-manifest",
        "crates/shell-runtime/Cargo.toml",
        "[package]\nname = \"quantick-shell-runtime\"\ndescription = \"non-egui\"\n\n\
         [dependencies]\ntokio = { workspace = true }\negui = { workspace = true }\n\n\
         [dev-dependencies]\negui_kittest = { workspace = true }\n\
         egui-phosphor = { workspace = true }\n",
    );
    let names: Vec<String> = check(root.path()).into_iter().map(|f| f.line).collect();
    assert_eq!(names.len(), 3, "{names:#?}");
    for name in ["egui", "egui-phosphor", "egui_kittest"] {
        assert!(
            names
                .iter()
                .any(|line| line.contains(&format!("depends on `{name}`"))),
            "{name}: {names:#?}"
        );
    }
    assert_eq!(
        check_file(root.path(), "crates/shell-runtime/Cargo.toml").len(),
        3
    );
}

#[test]
fn the_hook_reads_the_shell_runtime_too() {
    assert!(in_scope("crates/shell-runtime/src/audio/mod.rs"));
    assert!(!in_scope("crates/shell-runtime/src/metrics_tests.rs"));
    assert!(toolkit_free_manifest("crates/shell-runtime/Cargo.toml"));
    assert!(!toolkit_free_manifest("crates/ui-egui/Cargo.toml"));
}

/// The toolkit hides behind no manifest shape: a sub-table, a target's dev
/// sub-table, a rename and an alias the root's `[workspace.dependencies]`
/// renames are each the toolkit crate they name. A key that names the toolkit
/// is a finding whatever crate it renames; an innocent key renaming another
/// crate is not. The plain spelling is
/// [`the_shell_runtime_manifest_may_not_name_the_ui_toolkit`]'s.
#[test]
fn the_shell_runtime_manifest_may_not_name_the_ui_toolkit_in_any_shape() {
    let root = workspace(
        "headless-toolkit-manifest-shapes",
        "crates/shell-runtime/Cargo.toml",
        "[package]\nname = \"quantick-shell-runtime\"\n\n\
         [dependencies.egui]\nworkspace = true\n\n\
         [dependencies]\npainter = { package = \"eframe\", version = \"0.38\" }\n\
         icons = { workspace = true }\negui_free = { package = \"serde\", version = \"1\" }\n\
         json = { package = \"serde_json\", version = \"1\" }\n\n\
         [target.'cfg(windows)'.dev-dependencies.egui_kittest]\nworkspace = true\n",
    );
    fs::write(
        root.join("Cargo.toml"),
        "[workspace.dependencies]\nicons = { package = \"egui-phosphor\", version = \"0.15\" }\n",
    )
    .expect("the root manifest is writable");
    let names: Vec<String> = check(root.path()).into_iter().map(|f| f.line).collect();
    for name in [
        "egui",
        "eframe",
        "egui-phosphor",
        "egui_kittest",
        "egui_free",
    ] {
        assert!(
            names
                .iter()
                .any(|line| line.contains(&format!("depends on `{name}`"))),
            "{name}: {names:#?}"
        );
    }
    assert_eq!(
        names.len(),
        5,
        "the innocent `json` key and the crates it and `egui_free` rename are no toolkit: \
         {names:#?}"
    );
    assert_eq!(
        check_file(root.path(), "crates/shell-runtime/Cargo.toml").len(),
        5
    );
}

/// The window is told the time: in `ui-egui`'s production source a clock
/// read and each way of starting or parking a thread is a finding that cites
/// the feed's ownership, and its own UI toolkit and maps are not.
#[test]
fn the_window_may_own_the_toolkit_but_never_reads_the_clock() {
    let source = "\
fn t() { std::thread::spawn(|| {}); }
fn t2() { let _ = std::thread::Builder::new(); }
fn t3() { std::thread::scope(|_| {}); }
fn t4() { std::thread::sleep(std::time::Duration::ZERO); }
fn u() { let a = std::time::Instant::now(); }
fn v() { let b = std::time::SystemTime::now(); }
fn w(c: egui::Color32) {}
fn y() { let e = std::collections::HashMap::<u8, u8>::new(); }
async fn go() {}
";
    let root = workspace("headless-told-time", "crates/ui-egui/src/app.rs", source);
    let findings = check(root.path());
    assert_eq!(findings.len(), 6, "{:#?}", lines(&findings));
    assert!(
        findings.iter().all(|f| f.remedy == REMEDY_TOLD_TIME),
        "{:#?}",
        lines(&findings)
    );
    assert_eq!(
        findings[4].line,
        format!(
            "crates/ui-egui/src/app.rs:5: reaches `Instant::now` — the wall clock in the window, \
             which is told the time — {RULE_TOLD_TIME}"
        )
    );
    assert_eq!(
        check_file(root.path(), "crates/ui-egui/src/app.rs").len(),
        6,
        "the hook agrees"
    );
}

/// Tests may read the clock: a `*_tests.rs` file, a `tests/` directory and
/// an inline `#[cfg(test)]` module in `ui-egui` are no findings.
#[test]
fn the_window_s_tests_may_read_the_clock() {
    let clock = "fn u() { let a = std::time::Instant::now(); }\n";
    let root = workspace(
        "headless-told-time-tests",
        "crates/ui-egui/src/app_tests.rs",
        clock,
    );
    for path in [
        "crates/ui-egui/src/app/tests/mod.rs",
        "crates/ui-egui/src/tests.rs",
    ] {
        fs::create_dir_all(root.join(path).parent().expect("a directory"))
            .expect("scratch dirs are creatable");
        fs::write(root.join(path), clock).expect("the source is writable");
    }
    fs::write(
        root.join("crates/ui-egui/src/app.rs"),
        "fn a() {}\n#[cfg(test)]\nmod t {\n    fn u() { let a = std::time::Instant::now(); }\n}\n",
    )
    .expect("the source is writable");
    assert_eq!(check(root.path()), Vec::new());
    assert!(check_file(root.path(), "crates/ui-egui/src/app_tests.rs").is_empty());
}

/// A window site that cannot move is signed like any other: the entry
/// silences its own hit, and once the hit is gone the entry is stale.
#[test]
fn a_signed_window_site_is_silenced_and_then_goes_stale() {
    let root = workspace(
        "headless-told-time-signed",
        "crates/ui-egui/src/app.rs",
        "fn u() { let a = std::time::Instant::now(); }\n",
    );
    fs::create_dir_all(root.join("crates/guards")).expect("scratch dirs are creatable");
    crate::guard_manifest::write_section(
        root.path(),
        ALLOWLIST_FILE,
        ALLOWLIST_SECTION,
        "crates/ui-egui/src/app.rs Instant::now a reason the reviewer can read\n",
    )
    .expect("the allowlist is writable");
    assert_eq!(check(root.path()), Vec::new());
    assert!(check_file(root.path(), "crates/ui-egui/src/app.rs").is_empty());

    fs::write(root.join("crates/ui-egui/src/app.rs"), "fn u() {}\n")
        .expect("the source is writable");
    let findings = check(root.path());
    assert_eq!(findings.len(), 1, "{:#?}", lines(&findings));
    assert_eq!(findings[0].remedy, REMEDY_STALE);
}
