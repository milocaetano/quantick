//! The guards as a command.
//!
//! `--file <path>` is the edit-time question: one file, answered in milliseconds. The hook in
//! `.claude/hooks/` calls it after a write.
//!
//! `--tighten` lowers a recorded count to what the tree measures and never raises one. Nothing asks
//! for it: a count that fell is never a finding.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "a dev-only crate: a failed check or fixture panics like `assert!`"
)]

use std::path::{Path, PathBuf};
use std::process::ExitCode;

use quantick_guards::{
    GUARDS, error::GuardError, fold, ratchet, ratchets, remedies, report, workspace_root,
};

/// Turn whatever the caller typed, `./crates/ui-egui/src/app.rs` and an absolute path included,
/// into the workspace-relative spelling with forward slashes that every guard is keyed on.
///
/// A path that cannot be made relative is an error, never a silence that reads like clean.
fn relative_to(root: &Path, argument: &str) -> Result<String, GuardError> {
    let normalised = argument.replace('\\', "/");
    let trimmed = normalised.trim_start_matches("./").trim_end_matches('/');
    if trimmed.is_empty() {
        return Err(GuardError::invalid("--file was given an empty path"));
    }
    let candidate = Path::new(trimmed);
    if !candidate.is_absolute() {
        return Ok(trimmed.to_owned());
    }
    candidate
        .strip_prefix(root)
        .map(|rest| rest.to_string_lossy().replace('\\', "/"))
        .map_err(|_| {
            GuardError::invalid(format!(
                "{argument} is not inside {} — the guards can only speak about files in the \
                 workspace they were pointed at",
                root.display()
            ))
        })
}

// The modes are alternatives, not composable flags, and the usage says so.
const USAGE: &str = "\
usage: quantick-guards [--file <path>]
       quantick-guards (--tighten [--fold] | --report)

  (no arguments)   run every guard over the repository
  --file <path>    run every guard over one workspace-relative path
  --tighten        lower any baseline entry whose file has shrunk, in every
                   ratchet, and the !budget totals to match -- only downward
  --fold           after tightening, consolidate all signed fragments
  --report         print the repository's health numbers as a label<TAB>value
                   table; deterministic, so a diff between two runs is the
                   report of what changed between them

The three modes are alternatives; they cannot be combined.
Exit code 1 means a guard found something. --report exits 0:
it measures, they do not judge. The one exception is a --report measurement
that could not be taken: its row reads `failed`, the reason goes to stderr,
and the exit code is 1.";

fn main() -> ExitCode {
    // A set-but-empty variable is not a root: it would resolve every later `join` against the
    // process working directory.
    let root = std::env::var_os("QUANTICK_GUARDS_ROOT")
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(workspace_root);
    let args: Vec<String> = std::env::args().skip(1).collect();

    match args.first().map(String::as_str) {
        None => run_guards(&root, None),
        Some("--tighten") if args.len() == 1 => tighten(&root),
        Some("--tighten") if args.len() == 2 && args[1] == "--fold" => {
            if tighten(&root) != ExitCode::SUCCESS {
                return ExitCode::FAILURE;
            }
            match fold::run(&root) {
                Ok(()) => ExitCode::SUCCESS,
                Err(error) => {
                    eprintln!("{error}");
                    ExitCode::FAILURE
                }
            }
        }
        // Printed rather than returned as findings: these numbers describe the tree. Only a
        // measurement that could not be *taken* fails, so a script trusting exit 0 never reads a
        // `failed` row as a clean run.
        Some("--report") if args.len() == 1 => {
            let rendered = report::render(&root);
            print!("{}", rendered.table);
            if rendered.failures.is_empty() {
                return ExitCode::SUCCESS;
            }
            for failure in &rendered.failures {
                eprintln!("{failure}");
            }
            ExitCode::FAILURE
        }
        Some("--file") if args.len() == 2 => match relative_to(&root, &args[1]) {
            Ok(relative) => run_guards(&root, Some(relative)),
            Err(problem) => {
                eprintln!("{problem}\n\n{USAGE}");
                ExitCode::FAILURE
            }
        },
        Some("--file") if args.len() < 2 => {
            eprintln!("--file needs a path\n\n{USAGE}");
            ExitCode::FAILURE
        }
        // Everything left over is refused rather than ignored, so a clean exit always means the run
        // did what was asked.
        Some(mode @ ("--file" | "--tighten" | "--report")) => {
            // `--file` consumes the path beside it, the other two consume nothing: name only what
            // is unconsumed.
            let consumed = if mode == "--file" { 2 } else { 1 };
            eprintln!(
                "unexpected extra arguments: {}\n\n{USAGE}",
                args[consumed..].join(" ")
            );
            ExitCode::FAILURE
        }
        Some(other) => {
            eprintln!("unrecognised argument `{other}`\n\n{USAGE}");
            ExitCode::FAILURE
        }
    }
}

/// Run every guard, over the whole repository or over one file, and print
/// what each found.
fn run_guards(root: &std::path::Path, only: Option<String>) -> ExitCode {
    let mut clean = true;
    for guard in GUARDS {
        let violations = match &only {
            Some(path) => (guard.check_file)(root, path),
            None => (guard.check)(root),
        };
        if violations.is_empty() {
            continue;
        }
        clean = false;
        eprintln!("{}: {} finding(s)", guard.name, violations.len());
        for violation in &violations {
            eprintln!("{}", violation.line);
        }
        for remedy in remedies(&violations) {
            eprintln!("\n{remedy}\n");
        }
    }
    if clean {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}

/// Lower every baseline entry whose file has shrunk past the slack, and the `!budget` total with
/// it. Both directions are down only. Every ratchet in the registry runs, and the registry is the
/// only list.
fn tighten(root: &std::path::Path) -> ExitCode {
    let mut failed = false;
    for ratchet in ratchets() {
        failed |= tighten_one(
            root,
            ratchet.name,
            (ratchet.tighten)(root),
            &ratchet.policy.raises_dir(),
            ratchet.policy.budget_slack,
        );
    }
    if failed {
        ExitCode::FAILURE
    } else {
        ExitCode::SUCCESS
    }
}

/// Report one ratchet's tightening. Returns whether it failed.
fn tighten_one(
    root: &std::path::Path,
    name: &str,
    result: Result<Vec<String>, GuardError>,
    raises_dir: &str,
    slack: usize,
) -> bool {
    match result {
        Err(problem) => {
            eprintln!("{problem}");
            true
        }
        Ok(applied) if applied.is_empty() => {
            println!(
                "nothing to tighten in the {name} ratchet: no tracked file has shrunk past its \
                 slack, and the tracked total is within {slack} of the {}",
                ratchet::BUDGET_DIRECTIVE
            );
            false
        }
        Ok(applied) => {
            // The resolved absolute path: the root is compiled in from whichever worktree built
            // this binary, so a relative one could read as the caller's tree while the edit landed
            // in another.
            println!(
                "tightened {} number(s) with a cut file in {}:",
                applied.len(),
                root.join(raises_dir).display()
            );
            for line in &applied {
                println!("{line}");
            }
            false
        }
    }
}
