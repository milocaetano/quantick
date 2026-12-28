//! The guards command: it fails when a guard finds something, and its report
//! can be trusted.
//!
//! No test here judges this repository's tree: `cargo run -p quantick-guards`
//! does, in CI's `gate` job. Each rule's own tests sit
//! beside it in `src/`.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::process::Command;

use quantick_guards::{report, size, workspace_root};

/// The command is what fails a pull request, so a finding must reach its exit
/// code, and a guard that found something must not stop the ones after it: an
/// empty tree has findings from the first guard and from the last.
#[test]
fn the_command_fails_and_names_each_guard_that_found_something() {
    let empty = scratch_dir::ScratchDir::new("guards-over-empty-tree");
    let output = Command::new(env!("CARGO_BIN_EXE_quantick-guards"))
        .env("QUANTICK_GUARDS_ROOT", empty.path())
        .output()
        .expect("the guards binary runs");
    let findings = String::from_utf8_lossy(&output.stderr);
    assert_eq!(output.status.code(), Some(1), "{findings}");
    for guard in ["docking: ", "generated: "] {
        assert!(
            findings.lines().any(|line| line.starts_with(guard)),
            "no `{guard}` in:\n{findings}"
        );
    }
}

// --- `--report`, the mode that measures rather than judges -------------------
//
// These ask whether the report can be trusted to say the same thing twice, and
// whether its hand-written counting rule (a site that survives into production
// source) counts what it should.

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

/// `crate.lines.ui-egui` is the number the `app-lines` production cap holds: one
/// definition of the size of the UI crate, not two that can drift.
#[test]
fn the_report_row_is_the_number_the_app_lines_cap_holds() {
    let report = run_report();
    let row = report
        .lines()
        .find_map(|line| line.strip_prefix("crate.lines.ui-egui\t"))
        .expect("the row is printed");
    let measured = quantick_guards::app_lines::measured(&workspace_root());
    assert_eq!(
        Ok(row.to_owned()),
        measured.map(|[production, _]| production.1.to_string())
    );
}

/// The single-consumer list is printed, not only counted: every crate a `RANK`
/// row signs for appears as a row naming its one consumer.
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
        listed.contains(&"single_consumer.shell-runtime	ui-egui"),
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
        .args(["--report", "--extra"])
        .output()
        .expect("the guards binary runs");
    assert!(
        !output.status.success(),
        "an extra argument must not exit 0"
    );
    let complaint = String::from_utf8_lossy(&output.stderr);
    assert!(
        complaint.contains("--extra"),
        "the refusal names the unconsumed argument: {complaint}"
    );
    assert!(
        complaint.contains("--report"),
        "the usage string offers the mode that was asked for: {complaint}"
    );
}

#[path = "../src/scratch_dir.rs"]
mod scratch_dir;

/// A scan that fails is never printed as zero: `failed` where the number would be, a `scan.failed` count beside the
/// other scan rows, the reasons on stderr, and a non-zero exit, so neither a
/// reader nor a script can take the table for a clean measurement.
#[test]
fn the_report_says_failed_rather_than_zero_when_a_scan_fails() {
    let missing = scratch_dir::ScratchDir::new("report-failed-scan");
    let output = Command::new(env!("CARGO_BIN_EXE_quantick-guards"))
        .env("QUANTICK_GUARDS_ROOT", missing.path())
        .arg("--report")
        .output()
        .expect("the guards binary runs");
    let table = String::from_utf8_lossy(&output.stdout);
    let reasons = String::from_utf8_lossy(&output.stderr);
    for row in ["docking\tfailed", "scan.failed\t1"] {
        assert!(
            table.lines().any(|line| line == row),
            "no `{row}` in:\n{table}"
        );
    }
    assert!(
        reasons.lines().any(|line| line.starts_with("docking: ")),
        "stderr gives no reason:\n{reasons}"
    );
    assert!(!output.status.success(), "a failed scan must not exit 0");
}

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
