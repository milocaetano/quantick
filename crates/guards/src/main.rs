//! The guards as a command, for the two moments a `cargo test` run is the wrong shape of answer.
//!
//! `--file <path>` is the edit-time question: one file, one baseline read, milliseconds; the hook in `.claude/hooks/` calls it after every write.
//!
//! `--tighten` lowers every ratchet entry that has shrunk, since the correct number is already computed.
//!
//! Growth is deliberately not automated: raising a ceiling is the decision a reviewer must be able to argue with.

use std::path::{Path, PathBuf};
use std::process::ExitCode;

use quantick_guards::{
    GUARDS, delta, error::GuardError, fold, ratchet, remedies, report, workspace_root,
};

/// Turn whatever the caller typed into the workspace-relative, forward-slash spelling every guard is keyed on.
///
/// A path that cannot be made relative is an error rather than a silence.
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
usage: quantick-guards [--base-root <path>] [--file <path>]
       quantick-guards (--tighten [--fold] | --report)

  (no arguments)   run every guard over the repository
  --file <path>    run every guard over one workspace-relative path
  --base-root     compare aggregate growth with a checked-out merge base;
                  QUANTICK_GUARDS_BASE_ROOT supplies the same default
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
    // A set-but-empty variable is not a root: it would resolve every later `join` against the working directory.
    let root = std::env::var_os("QUANTICK_GUARDS_ROOT")
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(workspace_root);
    let mut args: Vec<String> = std::env::args().skip(1).collect();
    let mut base = std::env::var_os("QUANTICK_GUARDS_BASE_ROOT").map(PathBuf::from);
    if args.first().is_some_and(|arg| arg == "--base-root") {
        if args.get(1).is_none_or(String::is_empty) {
            eprintln!("--base-root needs a path\n\n{USAGE}");
            return ExitCode::FAILURE;
        }
        base = Some(PathBuf::from(&args[1]));
        args.drain(..2);
        if !args.is_empty() && args[0] != "--file" {
            eprintln!("--base-root only composes with --file\n\n{USAGE}");
            return ExitCode::FAILURE;
        }
    }

    match args.first().map(String::as_str) {
        None => run_guards(&root, None, base.as_deref()),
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
        // Printed rather than returned as findings: these numbers are not ratcheted. A measurement that could not be *taken* must fail,
        // so a script trusting exit 0 never reads `failed` rows as a clean run.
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
            Ok(relative) => run_guards(&root, Some(relative), base.as_deref()),
            Err(problem) => {
                eprintln!("{problem}\n\n{USAGE}");
                ExitCode::FAILURE
            }
        },
        Some("--file") if args.len() < 2 => {
            eprintln!("--file needs a path\n\n{USAGE}");
            ExitCode::FAILURE
        }
        // Everything left over is refused rather than ignored.
        Some(mode @ ("--file" | "--tighten" | "--report")) => {
            // `--file` consumes the path beside it; the other two consume nothing.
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

/// Run every guard, over the whole repository or over one file, and print what each found.
fn run_guards(root: &std::path::Path, only: Option<String>, base: Option<&Path>) -> ExitCode {
    let mut clean = true;
    for guard in GUARDS {
        let violations = match (base, &only) {
            (Some(base), _) if delta::applies(guard) => delta::check(root, base, guard),
            (_, only) => match only {
                Some(path) => (guard.check_file)(root, path),
                None => (guard.check)(root),
            },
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

/// Lower every baseline entry whose file has shrunk past the slack, and the `!budget` total with it; both directions are down only.
///
/// Every ratchet in the registry runs, and the registry is the only list, so a ratchet cannot be forgotten here.
fn tighten(root: &std::path::Path) -> ExitCode {
    let mut failed = false;
    for ratchet in GUARDS.iter().flat_map(|guard| guard.ratchets) {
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
            // The resolved absolute path: the root is compiled in from whichever worktree built this binary, so a relative path could read as the caller's own tree.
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
