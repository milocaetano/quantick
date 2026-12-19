//! The headless rule, checked instead of remembered.
//!
//! `CLAUDE.md` states it in one sentence: **everything below the shell layer
//! is headless — no UI, no network, no async, no wall clock**, and it names the
//! eleven crates it binds. Until this guard existed the sentence was enforced
//! by review alone, and review is exactly what it survived: `quantick-orderflow`
//! was extracted *as a headless crate* and arrived carrying `Instant::now()`.
//! Nothing failed. fmt, clippy, build and the whole suite stayed green, which
//! is the signature of every rule this crate exists to make mechanical.
//!
//! A clock in a domain crate is not a style problem. The determinism rule
//! downstream of it — same trades in, same bars out — is what makes a golden
//! test meaningful and what lets the chart, the backtest and the bot share one
//! aggregator. A crate that reads the wall clock cannot promise it, and the
//! promise fails silently: the golden fixture still passes, because the clock
//! only changes an answer under a load the fixture does not reproduce.
//!
//! # What is scanned, and what is deliberately not
//!
//! Only the crates `CLAUDE.md` names, and only their **production source** —
//! [`size::production_source`], the same definition the size ratchet rations
//! by, so there is one answer in this crate to "where does the test code
//! start?". A bench harness timing itself and a test that spells `Instant::now()`
//! to stand in for a caller's argument are not what the rule forbids; they
//! never ship, and reporting them would teach an author to write fewer tests.
//!
//! `feed` and the `feed-*` venue crates are out of scope by the same sentence
//! that puts the others in: the feed level *owns* the runtimes, the threads and
//! the clock, and stamps arrival. So is `gateway`, which owns the loopback
//! control listener, its threads and its clock for `ui-egui`. So is `ui-egui`'s
//! toolkit, which it owns (its clock and threads are scanned; see below), and
//! so are `backtest` and `mcp`, whose single wall-clock reads
//! `CLAUDE.md` documents by name. Widening the scan to them would produce
//! findings the rule does not ask for, which is how a guard gets switched off.
//!
//! # Identifiers, not substrings
//!
//! The first version of this scan matched text, and `pine` — a crate whose
//! whole job is refusing `timeframe.*` — lit up on every error message it
//! writes about clocks it does not have. So the scan tokenises: a hit is a
//! *sequence of identifiers*, so `Instant :: now` and `Instant::now` are the
//! same hit and `timeframe` is not one at all.
//!
//! Comments are stripped first, deliberately. Every `egui` and `HashMap` in
//! these crates today sits in a doc comment explaining the very rule this
//! guard enforces — "this crate never depends on egui", "`HashMap`'s
//! iteration order would fail that check". Documentation stays free to name
//! what it forbids, and the allowlist stays a record of real code rather than
//! of prose.
//!
//! # The allowlist
//!
//! A remaining hit is legitimate only with a signed reason, in
//! the [headless] section of `crates/guards/manifest.txt`: the file, the identifier, and the
//! sentence saying why. A stale entry — one naming a hit that no longer
//! exists — is itself a finding, because an allowlist nobody prunes becomes a
//! list of permissions granted to code that is gone, and the next author reads
//! it as precedent.
//!
//! There is no ratchet here and no recorded count. The tree is clean from the
//! commit that adds this guard, and a number to negotiate with is the one
//! thing that would let it drift back.
//!
//! # The shell's runtime
//!
//! [`TOOLKIT_FREE_CRATES`] are shell-layer crates: they may own threads, a
//! runtime and the wall clock, so the rest of the list does not apply to them.
//! The UI toolkit does. ADR 0001 keeps it out of `shell-runtime` so the crate
//! cannot turn into the window without one, and this scan holds that line with
//! the same matcher, over the crate's production source and its manifest's
//! dependency names.
//!
//! # The window is told the time
//!
//! [`TOLD_TIME_CRATES`] get the inverse: `ui-egui` owns the UI toolkit, and
//! only the clock and the thread entries are looked for in it. The window is
//! handed its frame's `now` and asks `quantick_shell_runtime` for any other
//! reading or worker, so the shell has one seam a test build can pin. A site
//! that cannot move is signed in the same allowlist, with its reason.

use std::fs;
use std::path::Path;

use crate::{Finding, size};

/// The crates `CLAUDE.md`'s headless sentence names, in the order it names
/// them.
///
/// A constant rather than a walk of `crates/`, because the rule is a list and
/// not a shape: `feed` and the venues sit in the same directory and are
/// exempt. `the_scanned_crates_are_the_ones_the_rule_names` checks this list
/// against that sentence, so a crate added to one and forgotten in the other
/// fails rather than going quietly unguarded.
pub const HEADLESS_CRATES: &[&str] = &[
    "ui-model",
    "alerts",
    "cli",
    "appearance",
    "backpressure",
    "chart",
    "chart-interaction",
    "drawings",
    "layers",
    "workspace",
    "engine",
    "orderbook",
    "orderflow",
    "trading",
    "control",
    "control-local",
    "control-host",
    "control-handlers",
    "control-wire",
    "operability",
    "indicators",
    "pine",
    "replay",
    "session",
    "sim",
    "sources",
    "stores",
    "paper",
    "strategy",
];

/// The shell-layer crates that may own threads, a runtime and the wall clock
/// but never the UI toolkit: only the [`FORBIDDEN`] entries carrying
/// [`UI_TOOLKIT`] are looked for in them.
pub const TOOLKIT_FREE_CRATES: &[&str] = &["shell-runtime"];

/// The shell crates that may own the UI toolkit but are told the time: only
/// the [`FORBIDDEN`] entries carrying [`WALL_CLOCK`] or [`A_THREAD`] are looked
/// for in them.
pub const TOLD_TIME_CRATES: &[&str] = &["ui-egui"];

/// The `because` of every clock entry in [`FORBIDDEN`].
const WALL_CLOCK: &str = "the wall clock";

/// The `because` of every thread entry in [`FORBIDDEN`].
const A_THREAD: &str = "a thread";

/// The rule a finding in a [`TOLD_TIME_CRATES`] crate cites.
const RULE_TOLD_TIME: &str = "CLAUDE.md: Architecture, `feed` owns the runtimes, threads and clock";

/// What the guard asks for when the window reads a clock or starts a thread.
pub const REMEDY_TOLD_TIME: &str = "The window reads a clock or starts a thread itself. Use the \
     frame's `now` its caller hands down, or call the owner in `quantick_shell_runtime` \
     (`metrics::instant_now`, `metrics::wall_clock_ms`, `threads::spawn_detached`). A site that \
     cannot move is signed in the [headless] section of `crates/guards/manifest.txt` with the file, the \
     identifier and the reason.";

/// The rule a finding in a [`TOOLKIT_FREE_CRATES`] crate cites.
const RULE_TOOLKIT_FREE: &str =
    "docs/architecture/decisions/0001-shell-layer-and-painter-extraction.md: Safety fences for R1";

/// What the guard asks for when a toolkit-free crate reaches the UI toolkit.
pub const REMEDY_TOOLKIT_FREE: &str = "The shell's runtime reaches the UI toolkit. It keeps \
     threads, sockets, sound and OS calls for the window and never paints: move the code that \
     names egui or eframe back into `ui-egui`, and call the runtime from there with plain data.";

/// One thing the headless rule forbids: how a finding spells it, and the
/// identifier sequence that finds it.
pub struct Forbidden {
    /// How the finding names it — the spelling an author recognises.
    pub name: &'static str,
    /// The consecutive identifiers that constitute a hit.
    ///
    /// Deliberately shorter than the display name where a call has more than
    /// one spelling: `use std::thread;` then `thread::spawn(…)` is the same
    /// call as `std::thread::spawn(…)`, and a needle insisting on the full
    /// path would miss the spelling this workspace actually writes. Matching
    /// the call rather than one way of writing it is the rule
    /// [`crate::scratch`] already settled on.
    pub identifiers: &'static [&'static str],
    /// Which half of the sentence this belongs to, for the finding's prose.
    pub because: &'static str,
}

/// The `because` every [`FORBIDDEN`] entry naming the UI toolkit carries.
///
/// Public so [`crate::ui_free`] asks this list which identifiers are the UI
/// library instead of keeping a second one: a UI crate added here is then UI
/// code to both guards, and the ratchet can never tell an author to move a
/// file into a headless crate that this guard would reject.
pub const UI_TOOLKIT: &str = "the UI toolkit";

/// Everything the scan looks for.
///
/// The four clauses of one sentence — no UI, no network, no async, no wall
/// clock — plus the determinism rule's `HashMap`, which belongs here rather
/// than in a guard of its own: an iteration order that differs between runs
/// breaks "same trades in, same bars out" exactly as a clock read does, and
/// these are the same crates.
pub const FORBIDDEN: &[Forbidden] = &[
    Forbidden {
        name: "tokio",
        identifiers: &["tokio"],
        because: "an async runtime",
    },
    Forbidden {
        name: "async fn",
        identifiers: &["async", "fn"],
        because: "an async function",
    },
    Forbidden {
        name: "std::thread::spawn",
        identifiers: &["thread", "spawn"],
        because: A_THREAD,
    },
    Forbidden {
        name: "std::thread::Builder",
        identifiers: &["thread", "Builder"],
        because: A_THREAD,
    },
    Forbidden {
        name: "std::thread::scope",
        identifiers: &["thread", "scope"],
        because: A_THREAD,
    },
    Forbidden {
        name: "std::thread::sleep",
        identifiers: &["thread", "sleep"],
        because: A_THREAD,
    },
    Forbidden {
        name: "SystemTime::now",
        identifiers: &["SystemTime", "now"],
        because: WALL_CLOCK,
    },
    Forbidden {
        name: "Instant::now",
        identifiers: &["Instant", "now"],
        because: WALL_CLOCK,
    },
    Forbidden {
        name: "egui",
        identifiers: &["egui"],
        because: UI_TOOLKIT,
    },
    Forbidden {
        name: "eframe",
        identifiers: &["eframe"],
        because: UI_TOOLKIT,
    },
    Forbidden {
        name: "HashMap",
        identifiers: &["HashMap"],
        because: "an iteration order that is not deterministic",
    },
    Forbidden {
        name: "HashSet",
        identifiers: &["HashSet"],
        because: "an iteration order that is not deterministic",
    },
];

/// Where the signed exceptions live.
pub const ALLOWLIST_FILE: &str = crate::guard_manifest::MANIFEST_FILE;
pub const ALLOWLIST_SECTION: &str = "headless";

/// The rule every finding from this guard cites.
const RULE: &str = "CLAUDE.md: Architecture, headless";

/// What the guard asks for when production source in a headless crate reaches
/// something the rule forbids.
pub const REMEDY: &str = "Production source in a crate `CLAUDE.md` calls headless reaches a runtime, a thread, the \
     wall clock, the UI toolkit or a non-deterministic map. Invert it: let the caller in `ui-egui` \
     or `feed` own the runtime and *tell* this crate what it needs, the way `replay` and \
     `strategy` are told how much time passed, and use `BTreeMap`/`Vec` where order must be \
     stable. If the site genuinely cannot ship a wrong answer, sign it in \
     the [headless] section of `crates/guards/manifest.txt` with the file, the identifier and the reason.";

/// What the guard asks for when the allowlist names something that is gone.
pub const REMEDY_STALE: &str = "An entry in the [headless] section of `crates/guards/manifest.txt` permits something no longer in the \
     source. Delete the line. An allowlist nobody prunes becomes a list of permissions granted \
     to code that is gone, which the next author reads as precedent.";

/// One signed exception.
struct Allowed {
    /// Workspace-relative path, with forward slashes.
    path: String,
    /// The [`Forbidden::name`] this line permits in that file.
    identifier: String,
    /// Line number in the allowlist, so a stale entry names itself.
    line: usize,
}

/// Read the allowlist. A missing file is an empty allowlist and no error: the
/// guard's clean state is zero exceptions, and refusing to run without the
/// file would make deleting it the cheapest way past the check.
///
/// Every other malformed shape *is* reported, through the returned findings —
/// a line naming an identifier the guard does not scan for, or a line with no
/// reason, is an exception nobody can audit.
fn allowlist(root: &Path) -> (Vec<Allowed>, Vec<Finding>) {
    let mut allowed = Vec::new();
    let mut findings = Vec::new();
    let Ok(lines) = crate::guard_manifest::read_section(root, ALLOWLIST_FILE, ALLOWLIST_SECTION)
    else {
        return (allowed, findings);
    };
    for section_line in &lines {
        let number = section_line.line + 1;
        let trimmed = section_line.raw.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        let mut fields = trimmed.splitn(3, char::is_whitespace);
        let (Some(path), Some(identifier), Some(reason)) =
            (fields.next(), fields.next(), fields.next())
        else {
            findings.push(Finding::new(
                format!(
                    "{ALLOWLIST_FILE}:{number}: `{trimmed}` is not `<path> <identifier> <reason>` \
                     — an exception with no reason is one nobody can audit — {RULE}"
                ),
                REMEDY_STALE,
            ));
            continue;
        };
        if reason.trim().is_empty() {
            findings.push(Finding::new(
                format!(
                    "{ALLOWLIST_FILE}:{number}: allows `{identifier}` in {path} with no reason — \
                     {RULE}"
                ),
                REMEDY_STALE,
            ));
            continue;
        }
        if !FORBIDDEN.iter().any(|f| f.name == identifier) {
            findings.push(Finding::new(
                format!(
                    "{ALLOWLIST_FILE}:{number}: allows `{identifier}`, which this guard does not \
                     scan for — {RULE}"
                ),
                REMEDY_STALE,
            ));
            continue;
        }
        allowed.push(Allowed {
            path: path.to_owned(),
            identifier: identifier.to_owned(),
            line: number,
        });
    }
    (allowed, findings)
}

/// One hit: a file, the line it is on, and what it reaches.
struct Hit {
    path: String,
    line: usize,
    forbidden: &'static Forbidden,
}

/// Every workspace-relative Rust file this guard reads, sorted, so findings
/// come out in the same order on every platform.
///
/// A crate directory that will not list is reported rather than skipped: a
/// green verdict over sources nobody opened is the failure this whole family
/// exists to remove.
fn sources(root: &Path, findings: &mut Vec<Finding>) -> Vec<String> {
    let crates: Vec<&str> = HEADLESS_CRATES
        .iter()
        .chain(TOOLKIT_FREE_CRATES)
        .chain(TOLD_TIME_CRATES)
        .copied()
        .collect();
    let (paths, unlisted) = rust_sources(root, &crates, &in_scope);
    for problem in unlisted {
        findings.push(Finding::new(format!("{problem} — {RULE}"), REMEDY));
    }
    paths
}

/// Every workspace-relative file under `crates/<name>/src/` for each of
/// `crates` that `in_scope` accepts, sorted; and each directory that would
/// not list, as `<dir>/: directory could not be listed: <error>`.
///
/// Shared with [`crate::durable_write`], so the two source scans cannot
/// disagree about what a walk that failed to open a directory owes the
/// author.
pub(crate) fn rust_sources(
    root: &Path,
    crates: &[&str],
    in_scope: &dyn Fn(&str) -> bool,
) -> (Vec<String>, Vec<String>) {
    let mut paths = Vec::new();
    let mut unlisted = Vec::new();
    for name in crates {
        let dir = root.join("crates").join(name).join("src");
        collect(&dir, root, in_scope, &mut paths, &mut unlisted);
    }
    paths.sort();
    (paths, unlisted)
}

fn collect(
    dir: &Path,
    root: &Path,
    in_scope: &dyn Fn(&str) -> bool,
    paths: &mut Vec<String>,
    unlisted: &mut Vec<String>,
) {
    let entries = match fs::read_dir(dir) {
        Ok(entries) => entries,
        // A directory that is not there is not this guard's finding to
        // make. A renamed or removed crate is what `graph`'s coverage check
        // and `the_scanned_crates_are_the_ones_the_rule_names` are for, and
        // reporting it twice would give the tree two voices on one problem.
        // Every other error still speaks: a locked or unreadable directory
        // must not produce a green verdict over sources nobody opened.
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return,
        Err(e) => {
            unlisted.push(format!(
                "{}/: directory could not be listed: {e}",
                relative_to(dir, root)
            ));
            return;
        }
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            collect(&path, root, in_scope, paths, unlisted);
            continue;
        }
        let relative = relative_to(&path, root);
        // Through `in_scope`, so the walk and `check_file` cannot disagree --
        // which they did while this arm carried its own `.rs` test.
        if in_scope(&relative) {
            paths.push(relative);
        }
    }
}

/// A workspace-relative path with forward slashes, so a finding reads the
/// same on either platform.
fn relative_to(path: &Path, root: &Path) -> String {
    path.strip_prefix(root)
        .unwrap_or(path)
        .to_string_lossy()
        .replace('\\', "/")
}

/// Whether a workspace-relative path is one this guard reads.
///
/// The single owner of that question, called by the walk and by
/// [`check_file`], so the whole-repo run and the edit-time hook can never
/// disagree about scope.
///
/// A path under a `tests/` directory, and a `*_tests.rs` file, are out of
/// scope, for the reason this module's own header gives: test code never
/// ships, so reporting it would teach an author to write fewer tests.
/// [`size::production_source`] already drops an *inline* `#[cfg(test)]`
/// module, which covered every test in the repository while every test lived
/// inside its host. A test module that moves out to `<host>/tests/mod.rs` is
/// a whole file the slice cannot see into, and without this the guard would
/// read a `#[test]` fn that reaches `Instant::now` as shipping production
/// code -- a finding against a file compiled out of the binary entirely.
///
/// Both spellings, because both are this repository's: `app/tests/` holds
/// twelve `*_tests.rs` files beside its `mod.rs`. [`crate::cycle::module_of`]
/// is the existing owner of that pair and the rule copied here; excluding
/// only the directory would leave the guard blind to the other half the day
/// a headless crate splits a suite the way `ui-egui` did.
fn in_scope(relative: &str) -> bool {
    relative.ends_with(".rs")
        && !is_test_path(relative)
        && (HEADLESS_CRATES.iter())
            .chain(TOOLKIT_FREE_CRATES)
            .chain(TOLD_TIME_CRATES)
            .any(|name| relative.starts_with(&format!("crates/{name}/src/")))
}

/// Whether a workspace-relative path lies in a [`TOLD_TIME_CRATES`] crate.
fn told_time(relative: &str) -> bool {
    TOLD_TIME_CRATES
        .iter()
        .any(|name| relative.starts_with(&format!("crates/{name}/")))
}

/// Whether a workspace-relative path lies in a [`TOOLKIT_FREE_CRATES`] crate.
fn toolkit_free(relative: &str) -> bool {
    TOOLKIT_FREE_CRATES
        .iter()
        .any(|name| relative.starts_with(&format!("crates/{name}/")))
}

/// The manifest of each [`TOOLKIT_FREE_CRATES`] crate.
fn toolkit_free_manifest(relative: &str) -> bool {
    TOOLKIT_FREE_CRATES
        .iter()
        .any(|name| relative == format!("crates/{name}/Cargo.toml"))
}

/// Every dependency a toolkit-free manifest names that is the UI toolkit, in
/// any table and any shape cargo accepts. A name is split at `-` and `_`, so
/// `egui-phosphor` and `egui_kittest` are the toolkit as much as `egui` is.
/// Both names an entry has are read, through [`crate::manifest`]: the key and
/// the crate its `package` renames, so neither a rename nor a sub-table can
/// hide the toolkit.
fn toolkit_dependencies(root: &Path, relative: &str) -> Vec<Finding> {
    let Ok(text) = fs::read_to_string(root.join(relative)) else {
        return Vec::new();
    };
    let mut names: Vec<String> = crate::manifest::read(root, &text)
        .into_iter()
        .flat_map(|dependency| [dependency.key, dependency.package])
        .collect();
    names.sort();
    names.dedup();
    names
        .into_iter()
        .filter(|name| {
            name.split(['-', '_']).any(|part| {
                forbidden_on(part)
                    .iter()
                    .any(|forbidden| forbidden.because == UI_TOOLKIT)
            })
        })
        .map(|name| {
            Finding::new(
                format!(
                    "{relative}: depends on `{name}` — {UI_TOOLKIT} in the shell's runtime — \
                     {RULE_TOOLKIT_FREE}"
                ),
                REMEDY_TOOLKIT_FREE,
            )
        })
        .collect()
}

/// Whether a crate-relative path holds test code rather than shipping source.
///
/// The same pair [`crate::cycle::module_of`] excludes. Stated once here so
/// the two arms of `in_scope` read as one rule.
pub(crate) fn is_test_path(relative: &str) -> bool {
    relative.split('/').any(|part| part == "tests")
        || relative.ends_with("/tests.rs")
        || relative.ends_with("_tests.rs")
}

/// Every hit in one file's production source.
///
/// The line numbers are the file's own, not the production slice's: an author
/// given the wrong line goes looking in the wrong place, and the slice drops
/// whole test modules out of the middle of a file.
///
/// Recovered from each retained line's byte offset rather than by walking the
/// file and the slice in step. Stepping looked simpler and was wrong: the
/// slice is a *subsequence*, and a blank line inside a test module matches the
/// next blank line of the slice, after which every number is off by the size
/// of the module. Offsets cannot desync, and they keep
/// [`size::production_source`] the one owner of where test code starts.
fn hits(source: &str, path: &str) -> Vec<Hit> {
    let toolkit_only = toolkit_free(path);
    let clock_only = told_time(path);
    let mut found = Vec::new();
    for (number, line) in numbered_production_lines(source) {
        for forbidden in forbidden_on(line) {
            if toolkit_only && forbidden.because != UI_TOOLKIT {
                continue;
            }
            if clock_only && ![WALL_CLOCK, A_THREAD].contains(&forbidden.because) {
                continue;
            }
            found.push(Hit {
                path: path.to_owned(),
                line: number,
                forbidden,
            });
        }
    }
    found
}

/// Each line of [`size::production_source`] with its one-based number in the
/// whole file. [`crate::durable_write`] numbers its findings through it too.
pub(crate) fn numbered_production_lines(source: &str) -> Vec<(usize, &str)> {
    let base = source.as_ptr() as usize;
    // Where each line of the file begins, strictly increasing.
    let starts: Vec<usize> = source
        .lines()
        .map(|line| line.as_ptr() as usize - base)
        .collect();
    size::production_source(source)
        .into_iter()
        .map(|line| {
            let offset = line.as_ptr() as usize - base;
            (starts.partition_point(|start| *start <= offset), line)
        })
        .collect()
}

/// Every [`FORBIDDEN`] entry one line of code reaches, in list order: its
/// comment stripped with quotes respected, then matched as whole identifiers.
///
/// The one matcher. [`crate::ui_free`] asks it whether a line names the UI
/// toolkit, so the two guards cannot disagree about what a reference is.
pub fn forbidden_on(line: &str) -> Vec<&'static Forbidden> {
    let tokens = code_identifiers(line);
    FORBIDDEN
        .iter()
        .filter(|forbidden| contains_sequence(&tokens, forbidden.identifiers))
        .collect()
}

/// A line with its comment removed, quotes respected.
///
/// Tracking the quote state costs ten lines and buys the direction the
/// approximation errs in: without it, a `//` inside a string literal would
/// blind the scan to everything after it on that line, which is an
/// under-report — the one direction a guard may not be wrong in.
///
/// Block comments are not tracked. That is a false positive on paper and none
/// in practice — this workspace's Rust holds a handful of block comments, none
/// of them naming a forbidden identifier — and the alternative is carrying
/// comment state across lines, which is a parser, in the crate that is allowed
/// no dependencies. If one ever appears, the finding says which line and the
/// fix is to reword it or to sign it.
pub(crate) fn without_comments(line: &str) -> &str {
    let bytes = line.as_bytes();
    let mut in_string = false;
    let mut index = 0;
    while index < bytes.len() {
        match bytes[index] {
            b'\\' if in_string => index += 1,
            // A char literal holding a quote -- `'"'`, and `b'"'` -- would
            // otherwise flip the string state and leave the scanner inside a
            // string it never entered, so a `//` after it on the same line
            // stops being stripped and the comment is scanned as code. Eight
            // lines in the headless crates carry one today, `control`'s
            // canonical JSON writer and `pine`'s lexer among them; the scan
            // was clean only because none of them also held a comment naming
            // a forbidden identifier.
            //
            // Only a literal that actually closes is consumed: `'a` is a
            // lifetime, and swallowing it would be the same desync wearing
            // the other hat.
            b'\'' if !in_string => {
                let after_escape = if bytes.get(index + 1) == Some(&b'\\') {
                    index + 2
                } else {
                    index + 1
                };
                if bytes.get(after_escape + 1) == Some(&b'\'') {
                    index = after_escape + 1;
                }
            }
            b'"' => in_string = !in_string,
            b'/' if !in_string && bytes.get(index + 1) == Some(&b'/') => return &line[..index],
            _ => {}
        }
        index += 1;
    }
    line
}

/// The identifiers of a line's code, its comment stripped: the tokens every
/// needle in this module and in [`crate::durable_write`] is matched against.
pub(crate) fn code_identifiers(line: &str) -> Vec<&str> {
    identifiers(without_comments(line))
}

/// The identifiers on a line, in order. Everything else — punctuation,
/// operators, the `::` between two halves of a path — is separator.
///
/// A hyphen between two word characters joins them into one token: that is a
/// kebab-case name (`ui-egui`, a package or a directory), which no Rust path
/// can spell, and rustfmt puts spaces around a binary minus. Without it the
/// shell crate's own path, `crates/ui-egui`, would read as the toolkit.
fn identifiers(line: &str) -> Vec<&str> {
    let bytes = line.as_bytes();
    let word = |at: usize| {
        bytes
            .get(at)
            .is_some_and(|byte| byte.is_ascii_alphanumeric() || *byte == b'_')
    };
    let mut found = Vec::new();
    let mut start = None;
    for at in 0..=bytes.len() {
        let joins = start.is_some() && bytes.get(at) == Some(&b'-') && word(at + 1);
        if word(at) || joins {
            start.get_or_insert(at);
        } else if let Some(begin) = start.take() {
            found.push(&line[begin..at]);
        }
    }
    found
}

/// Whether `needle` appears as consecutive elements of `tokens`.
pub(crate) fn contains_sequence(tokens: &[&str], needle: &[&str]) -> bool {
    if needle.is_empty() || needle.len() > tokens.len() {
        return false;
    }
    tokens.windows(needle.len()).any(|window| window == needle)
}

/// Turn one hit into its finding.
fn finding(hit: &Hit) -> Finding {
    if toolkit_free(&hit.path) {
        return Finding::new(
            format!(
                "{}:{}: reaches `{}` — {} in the shell's runtime — {RULE_TOOLKIT_FREE}",
                hit.path, hit.line, hit.forbidden.name, hit.forbidden.because
            ),
            REMEDY_TOOLKIT_FREE,
        );
    }
    if told_time(&hit.path) {
        return Finding::new(
            format!(
                "{}:{}: reaches `{}` — {} in the window, which is told the time — \
                 {RULE_TOLD_TIME}",
                hit.path, hit.line, hit.forbidden.name, hit.forbidden.because
            ),
            REMEDY_TOLD_TIME,
        );
    }
    Finding::new(
        format!(
            "{}:{}: reaches `{}` — {} in a crate the headless rule names — {RULE}",
            hit.path, hit.line, hit.forbidden.name, hit.forbidden.because
        ),
        REMEDY,
    )
}

/// Every unsigned hit in the headless crates, plus every stale or malformed
/// allowlist entry.
pub fn check(root: &Path) -> Vec<Finding> {
    let (allowed, mut findings) = allowlist(root);
    let mut used = vec![false; allowed.len()];
    let paths = sources(root, &mut findings);

    for path in &paths {
        let Ok(source) = fs::read_to_string(root.join(path)) else {
            findings.push(Finding::new(
                format!("{path}: could not be read — {RULE}"),
                REMEDY,
            ));
            continue;
        };
        for hit in hits(&source, path) {
            // The toolkit ban in the shell's runtime has no signed exception.
            let signed = if toolkit_free(&hit.path) {
                None
            } else {
                allowed
                    .iter()
                    .position(|a| a.path == hit.path && a.identifier == hit.forbidden.name)
            };
            match signed {
                Some(index) => used[index] = true,
                None => findings.push(finding(&hit)),
            }
        }
    }

    for (entry, was_used) in allowed.iter().zip(used) {
        if was_used {
            continue;
        }
        findings.push(Finding::new(
            format!(
                "{ALLOWLIST_FILE}:{}: allows `{}` in {}, which no longer reaches it — {RULE}",
                entry.line, entry.identifier, entry.path
            ),
            REMEDY_STALE,
        ));
    }
    for name in TOOLKIT_FREE_CRATES {
        findings.extend(toolkit_dependencies(
            root,
            &format!("crates/{name}/Cargo.toml"),
        ));
    }
    findings
}

/// The same scan for one file, for the edit-time hook.
///
/// Stale allowlist entries are deliberately not reported here: the file being
/// edited says nothing about whether some *other* file still needs its
/// exception, and a hook that accused an author of an unrelated stale line
/// after every write is a hook that gets turned off. The whole-repo run owns
/// that half.
pub fn check_file(root: &Path, relative: &str) -> Vec<Finding> {
    if toolkit_free_manifest(relative) {
        return toolkit_dependencies(root, relative);
    }
    if !in_scope(relative) {
        return Vec::new();
    }
    let (allowed, mut findings) = allowlist(root);
    findings.retain(|f| f.remedy != REMEDY_STALE);
    let Ok(source) = fs::read_to_string(root.join(relative)) else {
        findings.push(Finding::new(
            format!("{relative}: could not be read — {RULE}"),
            REMEDY,
        ));
        return findings;
    };
    for hit in hits(&source, relative) {
        if toolkit_free(&hit.path)
            || !allowed
                .iter()
                .any(|a| a.path == hit.path && a.identifier == hit.forbidden.name)
        {
            findings.push(finding(&hit));
        }
    }
    findings
}

/// How many findings the repository carries today. [`crate::report`] prints
/// it; the number is expected to be zero and is not ratcheted, because a
/// number to negotiate with is what would let the rule drift back.
pub fn findings(root: &Path) -> usize {
    check(root).len()
}

#[cfg(test)]
#[path = "headless_tests.rs"]
mod headless_tests;
