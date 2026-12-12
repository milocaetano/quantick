//! The registered repository guards, as the tests CI runs.
//!
//! Each is a thin shell over the library: the logic, its rationale and its
//! unit tests live in the module the failure names, and this file exists so
//! `cargo test --workspace` fails on a violation exactly as it did when these
//! were three files under `crates/ui-egui/tests/`. Nothing about the enforcement
//! moved — only the four minutes of `quantick-ui-egui` that used to stand between
//! an author and the answer.

use quantick_guards::{GUARDS, remedies, workspace_root};

/// The guards this file tests, in the order the tests below declare them.
///
/// Indexed by the tests rather than written beside them, so the drift check
/// cannot be satisfied by appending a name. A contributor who adds a guard and
/// only edits this list gets a compile error at the index that has no test,
/// instead of a green suite over a guard CI never runs — which is the failure
/// the check exists to prevent, and which a hand-kept list of names invites by
/// making "add the string" the obvious fix.
const TESTED: [&str; 22] = [
    "size",
    "language",
    "encoding",
    "context",
    "cycle",
    "generated",
    "scratch",
    "graph",
    "headless",
    "extension-boundary",
    "instruction_links",
    "app-ui-free",
    "evidence",
    "app-lines",
    "struct-width",
    "single-consumer",
    "impl-spread",
    "window-reach",
    "durable-write",
    "direct-paint",
    "panic-hygiene",
    "test-modules",
];

/// Run one named guard and fail with everything it found.
fn assert_clean(name: &str) {
    let guard = GUARDS
        .iter()
        .find(|guard| guard.name == name)
        .unwrap_or_else(|| panic!("`{name}` is a registered guard"));
    let violations = match std::env::var_os("QUANTICK_GUARDS_BASE_ROOT") {
        Some(base) => {
            quantick_guards::delta::check(&workspace_root(), std::path::Path::new(&base), guard)
        }
        None => (guard.check)(&workspace_root()),
    };
    assert!(
        violations.is_empty(),
        "{name} guard: {} finding(s)\n{}\n\n{}",
        violations.len(),
        violations
            .iter()
            .map(|f| f.line.as_str())
            .collect::<Vec<_>>()
            .join("\n"),
        remedies(&violations).join("\n\n")
    );
}

#[test]
fn no_tracked_file_grows_past_its_recorded_ceiling() {
    assert_clean(TESTED[0]);
}

#[test]
fn tracked_files_are_written_in_english() {
    assert_clean(TESTED[1]);
}

#[test]
fn sources_are_utf8_without_a_bom_or_mojibake() {
    assert_clean(TESTED[2]);
}

/// The registry is what the binary and these tests share; a guard added to
/// one and forgotten in the other would run in the command and never in CI,
/// which is the failure mode that looks green.
#[test]
fn every_guard_in_the_registry_has_a_test_here() {
    let missing: Vec<&str> = GUARDS
        .iter()
        .map(|guard| guard.name)
        .filter(|name| !TESTED.contains(name))
        .collect();
    assert!(
        missing.is_empty(),
        "guards with no test in this file: {missing:?} — each would run in the binary and never \
         in CI. Widening TESTED alone will not do: its length is fixed and every slot is indexed \
         by a #[test] above, so the next guard needs the next test."
    );
}

#[test]
fn no_context_file_grows_past_its_recorded_ceiling() {
    assert_clean(TESTED[3]);
}

/// The one this repository learned the hard way twice: a refactor that
/// welds two modules into a cycle leaves fmt, clippy, the build and the
/// whole suite green. This is the test that stops being green.
#[test]
fn no_crate_grows_a_module_cycle_past_its_recorded_ceiling() {
    assert_clean(TESTED[4]);
}

/// The generated indexes — the capability inventory and the hook registry —
/// must still say what the code says. A hand edit to either, a capability
/// registered without regenerating, or a hook read without being declared,
/// fails here.
#[test]
fn the_generated_indexes_match_the_code_they_describe() {
    assert_clean(TESTED[5]);
}

/// The one that keeps a red honest: a test naming its own temporary folder
/// after a process id inherits a reused id's leftovers and fails on the
/// previous run's files, while leaving the folder behind for ever. Neither
/// half is visible to fmt, clippy, the build or the suite.
#[test]
fn no_test_mints_a_temporary_path_outside_its_scratch_module() {
    assert_clean(TESTED[6]);
}

/// UI-free code keeps out of the UI crate: the production lines in
/// `crates/ui-egui` items that never name the UI library (whole files with no UI
/// line, items of files under the density cut) may not grow past the recorded
/// ceiling, and a ceiling left far above them asks for `--tighten`.
#[test]
fn app_ui_free_code_stays_within_its_ceiling() {
    assert_clean(TESTED[11]);
}

/// Execution evidence and goal files stay out of Git: a tracked archive,
/// capture or run dossier is 31 MB of history nobody reads again.
#[test]
fn no_execution_evidence_or_goal_file_is_carried_by_git() {
    assert_clean(TESTED[12]);
}

/// The UI crate does not grow: its absolute production lines stay within the
/// recorded ceiling, and a ceiling left far above them asks for `--tighten`.
#[test]
fn the_ui_crate_stays_within_its_absolute_ceiling() {
    assert_clean(TESTED[13]);
}

/// No struct gains a field past its recorded count, and one that lost a field
/// has had its count tightened.
#[test]
fn no_struct_grows_past_its_recorded_field_count() {
    assert_clean(TESTED[14]);
}

/// A crate with exactly one shipped consumer is signed for, and every signed
/// exemption still describes a single-consumer crate.
#[test]
fn every_single_consumer_crate_is_signed_for() {
    assert_clean(TESTED[15]);
}

/// No type in a crate over 20,000 production lines spreads its inherent impls
/// over more files than the signed ceiling, and a spread that fell has had
/// the ceiling tightened.
#[test]
fn no_type_spreads_its_impls_past_the_recorded_ceiling() {
    assert_clean(TESTED[16]);
}

/// The window reaches no further into the UI crate than its signed ceiling,
/// and a reach that fell has had the ceiling tightened.
#[test]
fn the_window_reaches_no_further_than_the_recorded_ceiling() {
    assert_clean(TESTED[17]);
}

/// No file in the UI crate calls an egui painter more often than its signed
/// count, a file with no entry calls none, and a count that fell has had its
/// ceiling tightened.
#[test]
fn no_file_paints_through_egui_past_its_recorded_count() {
    assert_clean(TESTED[19]);
}

/// No production file declares an inline `#[cfg(test)] mod x { .. }` past its
/// signed count, and a count that fell has had its ceiling tightened.
#[test]
fn no_file_gains_an_inline_test_module_past_its_recorded_count() {
    assert_clean(TESTED[21]);
}

// --- `--report`, the mode that measures rather than judges -------------------
//
// The guard tests above ask whether the repository is within its ceilings.
// These ask whether the report describing it can be trusted to say the same
// thing twice, and whether its two hand-written counting rules — a struct's
// fields, and a site that survives into production source — count what the
// mission said they should.

use std::io::Write as _;
use std::process::{Command, Stdio};

use quantick_guards::{report, size, struct_width};

/// One `pub struct` whose fields sit at one indent, wrapped in the things
/// that have to be ignored around them: a doc comment, an attribute, a
/// generic parameter on the header, a nested type whose own fields sit
/// deeper, and a trailing item after the closing brace.
fn fixture_struct(fields: usize) -> String {
    let mut source = String::from(
        "//! A module.\n\
         \n\
         /// A type.\n\
         #[derive(Debug)]\n\
         pub struct Wide<T> {\n\
         \x20   /// The first one, documented.\n\
         \x20   pub kind: T,\n\
         \x20   pub(crate) shared: usize,\n",
    );
    for index in 0..fields {
        source.push_str(&format!("    field_{index}: usize,\n"));
    }
    source.push_str(
        "    nested: Inner,\n\
         }\n\
         \n\
         struct Inner {\n\
         \x20   deep: usize,\n\
         }\n",
    );
    source
}

/// The rule the mission stated: a field is a `name:` line at one indent
/// inside a struct body. Everything at another indent, and everything
/// without a colon, is not a field.
#[test]
fn a_struct_is_as_wide_as_its_fields_at_one_indent() {
    let source = fixture_struct(struct_width::WIDE_STRUCT_FIELDS);
    let production = size::production_source(&source);
    // Three hand-written fields — `kind`, `shared` and `nested` — plus the
    // generated ones. The doc comment, the attribute, the generic header, the
    // closing braces and the private `Inner` all count for nothing.
    assert_eq!(
        struct_width::wide_structs(&production),
        vec![("Wide".to_owned(), struct_width::WIDE_STRUCT_FIELDS + 3)]
    );
}

/// The threshold is a threshold. A struct one field short of it is ordinary,
/// and an ordinary struct on this list would bury the four types the sprint
/// is actually arguing about.
#[test]
fn a_struct_below_the_field_threshold_is_not_wide() {
    let source = fixture_struct(struct_width::WIDE_STRUCT_FIELDS - 4);
    let production = size::production_source(&source);
    assert!(struct_width::wide_structs(&size::production_source(&source)).is_empty());
    // …and the counting itself still ran, rather than the fixture being
    // malformed in a way that would pass this test for the wrong reason.
    assert!(production.iter().any(|line| line.contains("field_0")));
}

/// A struct is counted whatever its visibility — deleting `pub` is not an
/// architectural improvement — while a tuple or unit struct has no fields of
/// this shape.
#[test]
fn every_brace_bodied_struct_declares_fields_whatever_its_visibility() {
    let mut source = String::from(
        "struct Private {
",
    );
    for index in 0..struct_width::WIDE_STRUCT_FIELDS {
        source.push_str(&format!(
            "    field_{index}: usize,
"
        ));
    }
    source.push_str(
        "}

pub struct Tuple(usize, usize);
pub struct Unit;
",
    );
    let production = size::production_source(&source);
    assert_eq!(
        struct_width::wide_structs(&production),
        vec![("Private".to_owned(), struct_width::WIDE_STRUCT_FIELDS)]
    );
}

/// The property the whole report rests on: a site inside a test module is not
/// a site the repository still carries. Counting it would score the branch
/// that moved tests out of a production file as no improvement at all.
#[test]
fn a_site_inside_a_test_module_is_not_counted() {
    let allow_index = report::SITES
        .iter()
        .position(|(label, _)| *label == "site.allow")
        .expect("the allow site is registered");
    let process_index = report::SITES
        .iter()
        .position(|(label, _)| *label == "site.process_id")
        .expect("the process-id site is registered");

    let source = "\
#[allow(dead_code)]
pub fn live() -> u32 {
    std::process::id()
}

#[cfg(test)]
mod tests {
    #[allow(unused)]
    fn scratch() -> String {
        format!(\"{}\", std::process::id())
    }
}
";
    let production = size::production_source(source);
    let counts = report::site_counts(&production);
    assert_eq!(counts[allow_index], 1, "only the production `allow` counts");
    assert_eq!(
        counts[process_index], 1,
        "only the production `process::id()` counts"
    );

    // The same file with its test module deleted must count identically —
    // which is what makes the number a measure of production code rather than
    // of how a file happens to be laid out.
    let without_tests: String = source
        .lines()
        .take_while(|line| !line.starts_with("#[cfg(test)]"))
        .map(|line| format!("{line}\n"))
        .collect();
    assert_eq!(
        report::site_counts(&size::production_source(&without_tests)),
        counts
    );
}

/// The mode's whole point. Two runs over the same tree must produce the same
/// bytes, or a diff between a report taken before a merge and one taken after
/// describes the reporter rather than the merge.
///
/// Run as the command rather than as [`report::render`], because the wiring
/// between the two is part of what has to hold: a mode that printed a summary
/// line or a path from the build machine would pass a library-level check and
/// fail the one use the report has.
#[test]
fn the_report_is_byte_identical_across_runs() {
    let first = run_report();
    let second = run_report();
    assert_eq!(
        first, second,
        "two --report runs over the same tree disagreed"
    );
    // A report of nothing is byte-identical too, and would pass the check
    // above while saying nothing at all.
    assert!(
        first.lines().count() > 20,
        "the report printed {} line(s); it should carry one per number",
        first.lines().count()
    );
    assert!(
        first.lines().all(|line| line.matches('\t').count() == 1),
        "every row is one label, one tab, one value"
    );
    assert!(
        first.lines().any(|line| line == "scan.failed\t0"),
        "every measurement of this repository was taken"
    );
}

/// `ui-egui.lines.without_egui` is the number the `app-ui-free` ratchet rations,
/// not a second count of the same idea: two definitions of "UI-free" would
/// let the report and the guard disagree with nothing to fail.
#[test]
fn the_report_row_is_the_number_the_ui_free_ratchet_rations() {
    let report = run_report();
    let value = |label: &str| {
        report
            .lines()
            .find_map(|line| line.strip_prefix(&format!("{label}\t")))
            .unwrap_or_else(|| panic!("no `{label}` row in:\n{report}"))
            .to_owned()
    };
    assert_eq!(
        value("ui-egui.lines.without_egui"),
        value("ratchet.app-ui-free.measured")
    );
}

/// `crate.lines.ui-egui` is the number the `app-lines` ratchet rations: one
/// definition of the size of the UI crate, not two that can drift.
#[test]
fn the_report_row_is_the_number_the_app_lines_ratchet_rations() {
    let report = run_report();
    let value = |label: &str| {
        report
            .lines()
            .find_map(|line| line.strip_prefix(&format!("{label}	")))
            .unwrap_or_else(|| {
                panic!(
                    "no `{label}` row in:
{report}"
                )
            })
            .to_owned()
    };
    assert_eq!(
        value("crate.lines.ui-egui"),
        value("ratchet.app-lines.measured")
    );
}

/// The single-consumer list is printed, not only counted: every crate the
/// exemption file signs for appears as a row naming its one consumer.
#[test]
fn the_report_names_every_single_consumer_crate() {
    let report = run_report();
    let listed: Vec<&str> = report
        .lines()
        .filter(|line| line.starts_with("single_consumer."))
        .collect();
    let counted = report
        .lines()
        .find_map(|line| line.strip_prefix("graph.single_consumer	"))
        .expect("the count row is printed");
    assert_eq!(listed.len().to_string(), counted, "{listed:?}");
    assert!(
        listed.contains(&"single_consumer.feed	ui-egui"),
        "{listed:?}"
    );
}

/// The modes are alternatives. `--report` with anything beside it is refused
/// rather than ignored, because a mistyped invocation that exits 0 having
/// done half of what was asked is the failure the usage string was rewritten
/// to prevent.
#[test]
fn the_report_mode_refuses_extra_arguments() {
    let output = Command::new(env!("CARGO_BIN_EXE_quantick-guards"))
        .args(["--report", "--tighten"])
        .output()
        .expect("the guards binary runs");
    assert!(
        !output.status.success(),
        "an extra argument must not exit 0"
    );
    let complaint = String::from_utf8_lossy(&output.stderr);
    assert!(
        complaint.contains("--tighten"),
        "the refusal names the unconsumed argument: {complaint}"
    );
    assert!(
        complaint.contains("--report"),
        "the usage string offers the mode that was asked for: {complaint}"
    );
}

#[test]
fn delta_and_fold_flags_reject_incomplete_or_mixed_modes() {
    let root = scratch_dir::ScratchDir::new("ratchet-cli-arguments");
    for args in [
        vec!["--base-root"],
        vec!["--base-root", ""],
        vec!["--base-root", ".", "--report"],
        vec!["--base-root", ".", "--tighten", "--fold"],
        vec!["--fold"],
        vec!["--tighten", "--fold", "unexpected"],
    ] {
        let output = Command::new(env!("CARGO_BIN_EXE_quantick-guards"))
            .env("QUANTICK_GUARDS_ROOT", root.path())
            .env_remove("QUANTICK_GUARDS_BASE_ROOT")
            .args(&args)
            .output()
            .unwrap();
        assert!(!output.status.success(), "{args:?}");
        assert!(
            String::from_utf8_lossy(&output.stderr).contains("usage:"),
            "{args:?}"
        );
    }
    assert_eq!(std::fs::read_dir(root.path()).unwrap().count(), 0);
}

#[test]
fn delta_validates_aggregates_even_for_an_unrelated_file() {
    let root = workspace_root();
    for explicit in [true, false] {
        let mut command = Command::new(env!("CARGO_BIN_EXE_quantick-guards"));
        command
            .env("QUANTICK_GUARDS_ROOT", &root)
            .env("QUANTICK_GUARDS_BASE_ROOT", &root);
        if explicit {
            command.arg("--base-root").arg(&root);
        }
        let output = command.args(["--file", "unrelated.txt"]).output().unwrap();
        assert!(!output.status.success());
        assert!(
            String::from_utf8_lossy(&output.stderr)
                .contains("base root must be a separate checkout")
        );
    }
}

#[path = "../src/scratch_dir.rs"]
mod scratch_dir;

/// Every registered ratchet measures this repository, and refuses to measure
/// a tree it cannot scan instead of reporting the zero it found there. Walked
/// through the registry, so a ratchet added later is held to it without an
/// edit here: the extension boundary printed 0 for a failed scan (#365)
/// because nothing asked this of it.
#[test]
fn every_ratchet_fails_to_measure_a_tree_it_cannot_scan() {
    let missing = scratch_dir::ScratchDir::new("report-missing-root");
    for guard in GUARDS {
        let Some(ratchet) = &guard.ratchet else {
            continue;
        };
        let name = guard.name;
        let real = (ratchet.measured)(&workspace_root());
        assert!(
            real.is_ok(),
            "{name} could not measure this repository: {real:?}"
        );
        let failed = (ratchet.measured)(missing.path());
        assert!(
            failed.is_err(),
            "{name} measured {failed:?} over an empty tree instead of failing"
        );
    }
}

/// The same property through the command, which is where a reader meets it:
/// `failed` where the number would be, a `scan.failed` count beside the
/// other scan rows, the reasons on stderr, and a non-zero exit, so neither a
/// reader nor a script can take the table for a clean measurement.
#[test]
fn the_report_says_failed_rather_than_zero_when_a_scan_fails() {
    let missing = scratch_dir::ScratchDir::new("report-failed-scan");
    let output = Command::new(env!("CARGO_BIN_EXE_quantick-guards"))
        .env_remove("QUANTICK_GUARDS_BASE_ROOT")
        .env("QUANTICK_GUARDS_ROOT", missing.path())
        .arg("--report")
        .output()
        .expect("the guards binary runs");
    let table = String::from_utf8_lossy(&output.stdout);
    let reasons = String::from_utf8_lossy(&output.stderr);
    let ratchets: Vec<&str> = GUARDS
        .iter()
        .filter(|guard| guard.ratchet.is_some())
        .map(|guard| guard.name)
        .collect();
    for name in &ratchets {
        let row = format!("ratchet.{name}.measured\tfailed");
        assert!(
            table.lines().any(|line| line == row),
            "no `{row}` in:\n{table}"
        );
        assert!(
            reasons
                .lines()
                .any(|line| line.starts_with(&format!("{name}: "))),
            "stderr gives no reason for {name}:\n{reasons}"
        );
    }
    let count = format!("scan.failed\t{}", ratchets.len());
    assert!(
        table.lines().any(|line| line == count),
        "no `{count}` in:\n{table}"
    );
    assert!(!output.status.success(), "a failed scan must not exit 0");
}

/// `--blast-radius` measures; it never judges, so it exits 0 whatever it is
/// handed — a table, an empty table, or a complaint about stdin.
///
/// Graded through the compiled binary rather than through [`blast_radius::measure`],
/// because the exit code is the one property the unit tests structurally cannot
/// see: they call a function that returns a report, and the mode's promise is
/// about the process. A report-only mode that exits non-zero is a mode that
/// fails a build, which is the whole thing it is not allowed to do.
#[test]
fn the_blast_radius_mode_measures_and_never_judges() {
    for (name, input) in [
        ("a real diff", REAL_DIFF),
        ("an empty diff", ""),
        ("input that is not a diff", "this is not a diff at all\n"),
    ] {
        let mut child = Command::new(env!("CARGO_BIN_EXE_quantick-guards"))
            .arg("--blast-radius")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("the guards binary runs");
        child
            .stdin
            .take()
            .expect("stdin is piped")
            .write_all(input.as_bytes())
            .expect("the diff is writable to stdin");
        let output = child.wait_with_output().expect("the binary finishes");

        assert!(
            output.status.success(),
            "--blast-radius exited {:?} on {name}: {}",
            output.status.code(),
            String::from_utf8_lossy(&output.stderr)
        );

        // The totals are printed for every input, so an empty table is still a
        // table and never an empty answer.
        let table = String::from_utf8(output.stdout).expect("the table is UTF-8");
        for label in [
            "blast.files_touched\t",
            "blast.pre_existing_files_touched\t",
            "blast.insertions\t",
            "blast.files_unmeasured\t",
            "blast.files_unreadable\t",
            "blast.files_stale\t",
        ] {
            assert!(
                table.contains(label),
                "{name} produced no `{label}` row:\n{table}"
            );
        }
    }
}

/// The mode consumes nothing beside itself, like `--report`.
#[test]
fn the_blast_radius_mode_refuses_extra_arguments() {
    let output = Command::new(env!("CARGO_BIN_EXE_quantick-guards"))
        .args(["--blast-radius", "--report"])
        .output()
        .expect("the guards binary runs");
    assert!(
        !output.status.success(),
        "an extra argument must not exit 0"
    );
    let complaint = String::from_utf8_lossy(&output.stderr);
    assert!(
        complaint.contains("--report"),
        "the refusal names the unconsumed argument: {complaint}"
    );
}

/// A diff over a file this repository really holds, so the mode has something
/// to read from the working tree rather than only totals to print.
const REAL_DIFF: &str = "\
diff --git a/crates/guards/src/lib.rs b/crates/guards/src/lib.rs
--- a/crates/guards/src/lib.rs
+++ b/crates/guards/src/lib.rs
@@ -1,1 +1,2 @@
+//! An added line that is not in the file.
 //! Repository guards for the things the compiler cannot see.
";

/// Run the command and hand back its stdout, failing loudly on a non-zero
/// exit — `--report` measures the tree and never judges it, so the only way
/// it can fail is by not working.
fn run_report() -> String {
    let output = Command::new(env!("CARGO_BIN_EXE_quantick-guards"))
        .arg("--report")
        .output()
        .expect("the guards binary runs");
    assert!(
        output.status.success(),
        "--report exited {:?}: {}",
        output.status.code(),
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout).expect("the report is UTF-8")
}

/// The one-way crate graph. It lived under `crates/pine/tests/` until this
/// guard replaced it, where it ran only when a session happened to be
/// building `pine` — so the check that answers "did I just add a reverse
/// edge?" was the most expensive question in the repository to ask.
#[test]
fn the_crate_graph_runs_one_way() {
    assert_clean(TESTED[7]);
}

/// Everything below the shell layer stays headless. Enforced by nothing at all until
/// this guard, which is how `quantick-orderflow` was extracted *as a headless
/// crate* carrying `Instant::now()` with fmt, clippy, the build and the whole
/// suite green.
#[test]
fn the_crates_below_app_stay_headless() {
    assert_clean(TESTED[8]);
}

/// The trader's files are replaced through `durable_file`, or signed for.
#[test]
fn the_traders_files_are_written_through_the_durable_helper() {
    assert_clean(TESTED[18]);
}

#[test]
fn protected_root_shapes_and_implementation_caps_hold() {
    assert_clean(TESTED[9]);
}

#[test]
fn instruction_entrypoint_links_resolve() {
    assert_clean(TESTED[10]);
}
