//! The guards as a command, for the two moments a `cargo test` run is the
//! wrong shape of answer.
//!
//! `--file <path>` is the edit-time question: one file, one baseline read,
//! milliseconds. The hook in `.claude/hooks/` calls it after every write so a
//! ceiling is crossed and reported in the same breath, instead of surfacing
//! four minutes later at the end of a full suite run.
//!
//! `--tighten` is the other one. A ratchet asks for a file that shrank
//! to have its entry lowered, and that direction is always good news with the
//! correct number already computed — there is nothing for a human to decide,
//! only something to type. So the command types it.
//!
//! Growth is deliberately not automated. Raising a ceiling is the decision a
//! reviewer must be able to argue with, and a tool that raised it silently
//! would give back exactly the invisibility the guard exists to remove.

use std::path::{Path, PathBuf};
use std::process::ExitCode;

use quantick_guards::{
    GUARDS, blast_radius, delta, error::GuardError, fold, ratchet, remedies, report, workspace_root,
};

/// Turn whatever the caller typed into the workspace-relative spelling with
/// forward slashes that every guard is keyed on.
///
/// Without this, `--file ./crates/ui-egui/src/app.rs` and an absolute path — both
/// of which a shell tab-completes — fell out of scope in every guard and
/// exited 0 with no output. That is the silent all-clear this crate's own doc
/// comments spend paragraphs forbidding: a developer asks about a real file
/// and is told nothing, which reads exactly like clean.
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
// Written as an optional-flag grammar it read as though `--file x --tighten`
// would do both, while only the first argument was ever honoured — a mistyped
// invocation exiting 0 having done half of what was asked.
const USAGE: &str = "\
usage: quantick-guards [--base-root <path>] [--file <path>]
       quantick-guards (--tighten [--fold] | --report | --blast-radius)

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
  --blast-radius   read a unified diff on stdin and print, in the same
                   label<TAB>value shape, the production lines it deposited
                   into each pre-existing file the size guard tracks, largest
                   first, with the totals under them. Pre-existing files are
                   read from the working tree, which is the post-image the
                   diff describes when it is piped straight from
                   `git diff origin/main...HEAD`

The four modes are alternatives; they cannot be combined.
Exit code 1 means a guard found something. --report and --blast-radius exit 0:
they measure, they do not judge. The one exception is a --report measurement
that could not be taken: its row reads `failed`, the reason goes to stderr,
and the exit code is 1.";

fn main() -> ExitCode {
    // A set-but-empty variable is not a root. `var_os` hands back
    // `Some("")` for it, which resolves every later `join` against the
    // process working directory instead — the baseline read then fails while
    // the other guards report clean.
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
        // Printed rather than returned as findings. These numbers describe
        // the tree; none of them is ratcheted, and a measurement that can
        // fail a build is one people negotiate with instead of reading. A
        // measurement that could not be *taken* is different: the report is
        // then not describing the tree, and a script trusting exit 0 would
        // read `failed` rows as a clean run (#365).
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
        // Report-only for the same reason `--report` is, and it reads its
        // subject from stdin rather than measuring the tree: the diff a
        // reviewer wants the number for is often not the one checked out.
        Some("--blast-radius") if args.len() == 1 => {
            let mut diff = String::new();
            if let Err(problem) = std::io::Read::read_to_string(&mut std::io::stdin(), &mut diff) {
                // A diff that could not be read is not an empty diff, and a
                // table of zeroes is exactly what an empty diff prints. Say so
                // on stderr and still exit 0: the mode judges nothing, and a
                // reviewer who sees no table has been told why.
                eprintln!("the diff could not be read from stdin: {problem}");
                return ExitCode::SUCCESS;
            }
            print!(
                "{}",
                blast_radius::render(&blast_radius::measure(&root, &diff))
            );
            ExitCode::SUCCESS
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
        // Everything left over is refused rather than ignored. Silently
        // dropping a trailing argument is how a caller ends up trusting a
        // clean exit for a run that never did what they asked.
        Some(mode @ ("--file" | "--tighten" | "--report" | "--blast-radius")) => {
            // `--file` consumes the path beside it; the other two consume
            // nothing. Naming only what is actually unconsumed keeps the
            // message from accusing the caller of the argument they got right.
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
fn run_guards(root: &std::path::Path, only: Option<String>, base: Option<&Path>) -> ExitCode {
    let mut clean = true;
    for guard in GUARDS {
        let violations = match (base, &only) {
            (Some(base), _) if delta::selected(guard.name) => delta::check(root, base, guard),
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

/// Lower every baseline entry whose file has shrunk past the slack, and the
/// `!budget` total with it. Both directions are down only.
///
/// Every ratchet in the registry runs, and the registry is the only list —
/// a ratchet named here as well would be one somebody could add to `GUARDS`
/// and forget, after which it tightens nothing and says so nowhere. A
/// command that tightened code and quietly left the context or cycle
/// ceilings stale would report the good news it happened to know about, and
/// the author would find the other half as a failing test later, which is
/// exactly the shape of surprise this flag exists to remove.
fn tighten(root: &std::path::Path) -> ExitCode {
    let mut failed = false;
    for guard in GUARDS {
        let Some(ratchet) = &guard.ratchet else {
            continue;
        };
        failed |= tighten_one(
            root,
            guard.name,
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
            // The resolved absolute path, not the relative spelling. The root
            // is compiled in from whichever worktree built this binary, and
            // this repo runs many at once — a relative path in the success
            // line reads as the caller's own tree while the edit landed in
            // someone else's, whose `git status` then carries a change nobody
            // made on purpose.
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
