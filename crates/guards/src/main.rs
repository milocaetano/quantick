//! The guards as a command: every guard over the repository, or the repository's numbers.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "a dev-only crate: a failed check or fixture panics like `assert!`"
)]

use std::path::{Path, PathBuf};
use std::process::ExitCode;

use quantick_guards::{GUARDS, graph, remedies, report, workspace_root};

// The modes are alternatives, not composable flags, and the usage says so.
const USAGE: &str = "\
usage: quantick-guards [--report | --wasm-crates]

  (no arguments)   run every guard over the repository
  --report         print the repository's health numbers as a label<TAB>value
                   table; deterministic, so a diff between two runs is the
                   report of what changed between them
  --wasm-crates    print the crates CI checks for wasm32, as cargo `-p` arguments
Exit code 1 means a guard found something. --report exits 0:
it measures and does not judge. The one exception is a --report measurement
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
    let args: Vec<&str> = args.iter().map(String::as_str).collect();

    match args.as_slice() {
        [] => run_guards(&root),
        // Printed rather than returned as findings: a measurement that can
        // fail a build is one people negotiate with instead of reading. A
        // measurement that could not be *taken* is different: the report is
        // then not describing the tree, and a script trusting exit 0 would
        // read `failed` rows as a clean run.
        ["--report"] => {
            let rendered = report::render(&root);
            print!("{}", rendered.table);
            for failure in &rendered.failures {
                eprintln!("{failure}");
            }
            if rendered.failures.is_empty() {
                ExitCode::SUCCESS
            } else {
                ExitCode::FAILURE
            }
        }
        ["--wasm-crates"] => {
            for name in graph::names(|row| row.target == graph::Target::Wasm) {
                println!("-p quantick-{name}");
            }
            ExitCode::SUCCESS
        }
        // Everything else is refused rather than ignored. Silently dropping an
        // argument is how a caller ends up trusting a clean exit for a run
        // that never did what they asked.
        _ => {
            eprintln!("unrecognised arguments: {}\n\n{USAGE}", args.join(" "));
            ExitCode::FAILURE
        }
    }
}

/// Run every guard over the repository, and print what each found.
fn run_guards(root: &Path) -> ExitCode {
    let mut clean = true;
    for guard in GUARDS {
        let violations = (guard.check)(root);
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
