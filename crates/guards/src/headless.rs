//! The headless rule, checked instead of remembered.
//!
//! `CLAUDE.md` states it: **everything below the shell layer is headless: no UI, no
//! network, no async, no wall clock**. A clock in a domain crate breaks determinism (same
//! trades in, same bars out), and the break is silent because golden fixtures do not
//! reproduce the load that changes the answer.
//!
//! # What is scanned, and what is deliberately not
//!
//! Only the crates `CLAUDE.md` names, and only their **production source**, as
//! [`size::production_source`] defines it. Bench harnesses and tests never ship and are
//! not reported. `feed`, the `feed-*` crates, `gateway`, `ui-egui`, `backtest` and `mcp`
//! are out of scope: the rule exempts them by name.
//!
//! # Identifiers, not substrings
//!
//! The scan tokenises: a hit is a *sequence of identifiers*, so `Instant :: now` and
//! `Instant::now` are the same hit and `timeframe` is not one. Comments are stripped
//! first, so documentation stays free to name what it forbids.
//!
//! # The allowlist
//!
//! A remaining hit is legitimate only with a signed reason in
//! `crates/guards/headless-allowlist.txt`: the file, the identifier, and the sentence
//! saying why. A stale entry is itself a finding. There is no ratchet and no recorded
//! count: the tree is clean, and a number to negotiate with would let it drift back.

use std::fs;
use std::path::Path;

use crate::{Finding, size};

/// The crates `CLAUDE.md`'s headless sentence names, in the order it names them.
///
/// A constant rather than a walk of `crates/`, because the rule is a list, not a shape.
/// `the_scanned_crates_are_the_ones_the_rule_names` checks it against that sentence.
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

/// One thing the headless rule forbids: how a finding spells it, and what finds it.
pub struct Forbidden {
    /// How the finding names it — the spelling an author recognises.
    pub name: &'static str,
    /// The consecutive identifiers that constitute a hit.
    ///
    /// Shorter than the display name where a call has several spellings, so
    /// `use std::thread;` then `thread::spawn(…)` still matches, like [`crate::scratch`].
    pub identifiers: &'static [&'static str],
    /// Which half of the sentence this belongs to, for the finding's prose.
    pub because: &'static str,
}

/// The `because` every [`FORBIDDEN`] entry naming the UI toolkit carries.
///
/// Public so [`crate::ui_free`] reads the same list of UI identifiers.
pub const UI_TOOLKIT: &str = "the UI toolkit";

/// Everything the scan looks for: the four clauses of the sentence plus the determinism
/// rule's `HashMap`.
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
        because: "a thread",
    },
    Forbidden {
        name: "SystemTime::now",
        identifiers: &["SystemTime", "now"],
        because: "the wall clock",
    },
    Forbidden {
        name: "Instant::now",
        identifiers: &["Instant", "now"],
        because: "the wall clock",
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
pub const ALLOWLIST_FILE: &str = "crates/guards/headless-allowlist.txt";

/// The rule every finding from this guard cites.
const RULE: &str = "CLAUDE.md: Architecture, headless";

/// What the guard asks for when production source in a headless crate reaches something forbidden.
pub const REMEDY: &str = "Production source in a crate `CLAUDE.md` calls headless reaches a runtime, a thread, the \
     wall clock, the UI toolkit or a non-deterministic map. Invert it: let the caller in `ui-egui` \
     or `feed` own the runtime and *tell* this crate what it needs, the way `replay` and \
     `strategy` are told how much time passed, and use `BTreeMap`/`Vec` where order must be \
     stable. If the site genuinely cannot ship a wrong answer, sign it in \
     `crates/guards/headless-allowlist.txt` with the file, the identifier and the reason.";

/// What the guard asks for when the allowlist names something that is gone.
pub const REMEDY_STALE: &str = "An entry in `crates/guards/headless-allowlist.txt` permits something no longer in the \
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

/// Read the allowlist. A missing file is an empty allowlist, not an error.
///
/// Other malformed shapes are reported through the returned findings.
fn allowlist(root: &Path) -> (Vec<Allowed>, Vec<Finding>) {
    let mut allowed = Vec::new();
    let mut findings = Vec::new();
    let Ok(text) = fs::read_to_string(root.join(ALLOWLIST_FILE)) else {
        return (allowed, findings);
    };
    for (index, line) in text.lines().enumerate() {
        let number = index + 1;
        let trimmed = line.trim();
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

/// Every workspace-relative Rust file this guard reads, sorted for stable order.
///
/// A crate directory that will not list is reported rather than skipped.
fn sources(root: &Path, findings: &mut Vec<Finding>) -> Vec<String> {
    let (paths, unlisted) = rust_sources(root, HEADLESS_CRATES, &in_scope);
    for problem in unlisted {
        findings.push(Finding::new(format!("{problem} — {RULE}"), REMEDY));
    }
    paths
}

/// Every workspace-relative file under `crates/<name>/src/` for each of `crates` that
/// `in_scope` accepts, sorted; and each directory that would not list, as
/// `<dir>/: directory could not be listed: <error>`. Shared with [`crate::durable_write`].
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
        // A directory that is not there is not this guard's finding (the graph guard owns that);
        // every other error still speaks.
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
        // Through `in_scope`, so the walk and `check_file` agree.
        if in_scope(&relative) {
            paths.push(relative);
        }
    }
}

/// A workspace-relative path with forward slashes.
fn relative_to(path: &Path, root: &Path) -> String {
    path.strip_prefix(root)
        .unwrap_or(path)
        .to_string_lossy()
        .replace('\\', "/")
}

/// Whether a workspace-relative path is one this guard reads.
///
/// The single owner of that question, shared by the walk and [`check_file`]. A path under
/// a `tests/` directory and a `*_tests.rs` file are out of scope: test code never ships.
/// The pair matches [`crate::cycle::module_of`].
fn in_scope(relative: &str) -> bool {
    relative.ends_with(".rs")
        && !is_test_path(relative)
        && HEADLESS_CRATES
            .iter()
            .any(|name| relative.starts_with(&format!("crates/{name}/src/")))
}

/// Whether a crate-relative path holds test code rather than shipping source.
pub(crate) fn is_test_path(relative: &str) -> bool {
    relative.split('/').any(|part| part == "tests")
        || relative.ends_with("/tests.rs")
        || relative.ends_with("_tests.rs")
}

/// Every hit in one file's production source.
///
/// Line numbers are the file's own, recovered from each retained line's byte offset: the
/// slice is a subsequence, and stepping it in lockstep with the file desyncs after a
/// dropped test module.
fn hits(source: &str, path: &str) -> Vec<Hit> {
    let mut found = Vec::new();
    for (number, line) in numbered_production_lines(source) {
        for forbidden in forbidden_on(line) {
            found.push(Hit {
                path: path.to_owned(),
                line: number,
                forbidden,
            });
        }
    }
    found
}

/// Each line of [`size::production_source`] with its one-based number in the whole file.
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

/// Every [`FORBIDDEN`] entry one line of code reaches, in list order. The one matcher:
/// [`crate::ui_free`] asks it too.
pub fn forbidden_on(line: &str) -> Vec<&'static Forbidden> {
    let tokens = code_identifiers(line);
    FORBIDDEN
        .iter()
        .filter(|forbidden| contains_sequence(&tokens, forbidden.identifiers))
        .collect()
}

/// A line with its comment removed, quotes respected.
///
/// Tracking quotes keeps the approximation erring toward over-reporting: a `//` in a
/// string must not blind the scan. Block comments are not tracked; if one names a
/// forbidden identifier, reword it or sign it.
pub(crate) fn without_comments(line: &str) -> &str {
    let bytes = line.as_bytes();
    let mut in_string = false;
    let mut index = 0;
    while index < bytes.len() {
        match bytes[index] {
            b'\\' if in_string => index += 1,
            // A char literal holding a quote (`'"'`) must not flip the string state. Only a literal
            // that closes is consumed: `'a` is a lifetime.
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

/// The identifiers of a line's code, comment stripped.
pub(crate) fn code_identifiers(line: &str) -> Vec<&str> {
    identifiers(without_comments(line))
}

/// The identifiers on a line, in order; everything else is separator.
///
/// A hyphen between word characters joins them (`ui-egui` is a path, not the toolkit).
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
            match allowed
                .iter()
                .position(|a| a.path == hit.path && a.identifier == hit.forbidden.name)
            {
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
    findings
}

/// The same scan for one file, for the edit-time hook. Stale allowlist entries are not
/// reported here: the whole-repo run owns that half.
pub fn check_file(root: &Path, relative: &str) -> Vec<Finding> {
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
        if !allowed
            .iter()
            .any(|a| a.path == hit.path && a.identifier == hit.forbidden.name)
        {
            findings.push(finding(&hit));
        }
    }
    findings
}

/// How many findings the repository carries today, for [`crate::report`]; expected zero,
/// not ratcheted.
pub fn findings(root: &Path) -> usize {
    check(root).len()
}

#[cfg(test)]
#[path = "headless_tests.rs"]
mod headless_tests;
