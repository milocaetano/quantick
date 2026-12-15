//! Ratchet guard for module cycles inside a crate.
//!
//! Cargo rejects a cycle between crates but nothing rejects one between modules of a
//! crate. Two modules in a cycle cannot be read, moved or tested apart, which blocks
//! lifting a surface out to its own file.
//!
//! # What is measured
//!
//! One node per **top-level module** of a crate: `control::gateway` counts as
//! `control`, the granularity at which the crate root declares modules.
//!
//! One edge per **`use crate::` statement** in production code, from the module the
//! file belongs to, to the first path segment after `crate::`. Inline `crate::foo::bar`
//! paths are not counted: a doc link such as `[`size`](crate::size)` is not a
//! dependency.
//!
//! Test code is not measured, through [`crate::size::production_source`]. Root files
//! (`lib.rs`, `main.rs`) are skipped: a `crate::` path starts with a module name, so the
//! root has no incoming edges and cannot sit in a cycle.
//!
//! # Baseline
//!
//! Every crate not listed is capped at zero (the [`THRESHOLD`]), so a new cycle fails
//! the build. Signed entries record cycles that already existed and can only move down.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::Path;

use crate::Finding;
use crate::error::GuardError;
use crate::ratchet::{self, Policy};
use crate::size::production_source;

/// The number of cycles a crate may have without a signed baseline entry.
///
/// Zero: a cycle is a defect to fix, not a cost to weigh.
pub const THRESHOLD: usize = 0;

/// How far below its ceiling a crate may sit before the entry must be tightened.
/// Zero: an entry left above the real count is permission nobody re-earned.
pub const SLACK: usize = 0;

/// The recorded ceilings, workspace-relative.
pub const BASELINE_FILE: &str = "crates/guards/cycle-baseline.txt";

/// Both budget tolerances are zero for [`SLACK`]'s reason: this total
/// counts defects, and every movement in it is deliberate.
pub const BUDGET_SLACK: usize = 0;

/// See [`BUDGET_SLACK`].
pub const BUDGET_HEADROOM: usize = 0;

pub const REMEDY: &str = "A module cycle is two modules welded into one: neither can be read, moved or tested \
     without the other, and the next extraction out of the trunk is blocked by it. Break it \
     by moving what they share *down* into a module below both — `plot_area` came out of \
     `pane`, `paper_chrome` out of `paper_trading` — and not by re-exporting one from the \
     other, which hides the edge without removing it. If the cycle is genuinely deliberate, \
     write a new file in crates/guards/cycle-baseline.d/ named for the branch that raises the \
     crate's entry (`<crate> +N`) and lowers another (`<crate> -N`), with the reason beside it.";

pub const BUDGET_REMEDY: &str = "The cycle budget is every welded module pair this repository has signed for. It is the \
     one number that says whether the codebase is getting easier or harder to take apart, so \
     a new cycle is paid for by breaking an old one in the same change — not by raising the \
     cap.";

pub const BUDGET_SLACK_REMEDY: &str = "A signed cycle has been broken and the budget still reserves room for it. Good news with \
     the number already computed: run `cargo run -p quantick-guards -- --tighten`, which only \
     ever moves these numbers down.";

pub const BASELINE_REMEDY: &str = "The cycle baseline could not be read as data, so no crate was checked at all — this is a \
     syntax error in a data file, not a design problem. Each line is `path ceiling`, `#` \
     starts a comment, and exactly one `!budget <total>` caps the sum.";

pub const POLICY: Policy = Policy {
    baseline_file: BASELINE_FILE,
    threshold: THRESHOLD,
    slack: SLACK,
    budget_slack: BUDGET_SLACK,
    budget_headroom: BUDGET_HEADROOM,
    unit: "module cycles",
    remedy: REMEDY,
    budget_remedy: BUDGET_REMEDY,
    budget_slack_remedy: BUDGET_SLACK_REMEDY,
    baseline_remedy: BASELINE_REMEDY,
};

/// One strongly connected component larger than a single module, with the `use crate::`
/// statements that weld it.
#[derive(Debug, PartialEq, Eq)]
pub struct Cycle {
    /// The modules in the component, sorted.
    pub modules: Vec<String>,
    /// One `from -> to  (file, and N more)` line per edge inside the component, sorted.
    pub edges: Vec<String>,
}

/// What a walk of `crates/` found.
pub struct Measured {
    /// Cycle counts by crate path (`crates/ui-egui`), sorted.
    pub counts: Vec<(String, usize)>,
    /// The components behind those counts, by the same crate path.
    pub cycles: BTreeMap<String, Vec<Cycle>>,
    /// Files that exist and could not be read; an unseen edge is a cycle never found.
    pub unreadable: Vec<String>,
}

/// The module a source file belongs to, given its path relative to the crate's `src/`,
/// or `None` for the crate root and test trees.
pub fn module_of(relative: &str) -> Option<String> {
    if relative == "lib.rs" || relative == "main.rs" {
        return None;
    }
    let mut segments = relative.split('/');
    let head = segments.next()?;
    // A `tests/` directory, and `tests.rs` / `*_tests.rs` files: all `#[cfg(test)]`.
    let file = relative.rsplit('/').next().unwrap_or(relative);
    if relative.split('/').any(|segment| segment == "tests")
        || file == "tests.rs"
        || file.ends_with("_tests.rs")
    {
        return None;
    }
    Some(head.strip_suffix(".rs").unwrap_or(head).to_owned())
}

/// The first path segment of every `use crate::…` statement in a source file, in order,
/// duplicates kept.
///
/// A statement, not a substring: scanning starts only at the beginning of a statement,
/// so `crate::` in a doc comment or string is never an import. The use-tree is read
/// across lines by hand because grouped imports (`use crate::{a::A, b::B};` is two
/// edges) defeat a regular expression. Two statements on one line are two edges: a
/// clean run must mean clean.
pub fn use_targets(source: &str) -> Vec<String> {
    let lines: Vec<&str> = source.lines().collect();
    let mut targets = Vec::new();
    for (index, line) in lines.iter().enumerate() {
        let mut cursor = code(line);
        while let Some(rest) = statement(cursor) {
            // Rebuild the tail from the line list, which stays correct on CRLF files.
            let mut tail = String::from(rest);
            let mut next = index + 1;
            while !tail.contains(';') && next < lines.len() {
                tail.push('\n');
                tail.push_str(code(lines[next]));
                next += 1;
            }
            let consumed = read_use_tree(&tail, &mut targets);
            // Past the end of this line the statement ran on; otherwise look for another beside it.
            let Some(remainder) = rest.get(consumed + 1..) else {
                break;
            };
            cursor = remainder;
        }
    }
    targets
}

/// The part of a line that is code: everything before a `//`, so a comment inside a use
/// tree cannot contribute a module.
fn code(line: &str) -> &str {
    line.split("//").next().unwrap_or(line)
}

/// Whatever follows `use crate::` at the head of `text`, or `None` when
/// `text` does not begin a `use crate::` statement.
fn statement(text: &str) -> Option<&str> {
    let trimmed = text.trim_start();
    let head = trimmed
        .strip_prefix("pub(crate) ")
        .or_else(|| trimmed.strip_prefix("pub(super) "))
        .or_else(|| trimmed.strip_prefix("pub "))
        .unwrap_or(trimmed);
    head.strip_prefix("use crate::")
}

/// Read one use-tree, starting immediately after `crate::`, pushing the head segment of
/// every path it names. Returns the byte offset it stopped at.
fn read_use_tree(rest: &str, targets: &mut Vec<String>) -> usize {
    // Per brace level: whether identifiers are path heads (`crate::{a, b}` yes; `a::{X, Y}` no).
    let mut heads = vec![true];
    let mut pending = vec![true];
    let bytes = rest.as_bytes();
    let mut index = 0;
    while index < bytes.len() {
        let depth = heads.len() - 1;
        match bytes[index] {
            b'{' => {
                heads.push(heads[depth] && pending[depth]);
                pending.push(true);
                pending[depth] = false;
                index += 1;
            }
            b'}' => {
                if depth == 0 {
                    break;
                }
                heads.pop();
                pending.pop();
                index += 1;
            }
            b',' => {
                pending[depth] = true;
                index += 1;
            }
            b';' => break,
            byte if byte.is_ascii_alphanumeric() || byte == b'_' => {
                let from = index;
                while index < bytes.len()
                    && (bytes[index].is_ascii_alphanumeric() || bytes[index] == b'_')
                {
                    index += 1;
                }
                if pending[depth] {
                    pending[depth] = false;
                    if heads[depth] {
                        targets.push(rest[from..index].to_owned());
                    }
                }
            }
            _ => index += 1,
        }
    }
    index
}

/// Every strongly connected component larger than one module, sorted.
///
/// `edges` is `module -> (target, file)`, restricted to modules the crate has. A
/// reachability closure rather than Tarjan: simple loops a reviewer can check.
pub fn components(edges: &BTreeMap<String, BTreeSet<(String, String)>>) -> Vec<Cycle> {
    let modules: Vec<&String> = edges.keys().collect();
    let mut reaches: BTreeMap<&String, BTreeSet<&String>> = modules
        .iter()
        .map(|module| {
            let direct = edges[*module]
                .iter()
                .filter_map(|(target, _)| edges.get_key_value(target).map(|(key, _)| key))
                .collect();
            (*module, direct)
        })
        .collect();
    // Warshall: `via` is the module a path may pass through.
    for via in &modules {
        for from in &modules {
            if !reaches[*from].contains(*via) {
                continue;
            }
            let through: Vec<&String> = reaches[*via].iter().copied().collect();
            reaches.get_mut(*from).expect("module").extend(through);
        }
    }

    let mut grouped: Vec<Cycle> = Vec::new();
    let mut placed: BTreeSet<&String> = BTreeSet::new();
    for module in &modules {
        if placed.contains(*module) {
            continue;
        }
        let mutual: Vec<&String> = modules
            .iter()
            .copied()
            .filter(|other| {
                other == module
                    || (reaches[*module].contains(*other) && reaches[*other].contains(*module))
            })
            .collect();
        if mutual.len() < 2 {
            continue;
        }
        let names: BTreeSet<&String> = mutual.iter().copied().collect();
        placed.extend(names.iter().copied());
        // One line per edge of the graph, not per import; the representative file is the first
        // in path order, with the rest counted.
        let mut pairs: BTreeMap<(&String, &String), Vec<&String>> = BTreeMap::new();
        for member in &names {
            for (target, file) in &edges[*member] {
                if let Some(target) = names.get(target) {
                    pairs.entry((*member, *target)).or_default().push(file);
                }
            }
        }
        let inner: Vec<String> = pairs
            .into_iter()
            .map(|((from, to), mut files)| {
                files.sort();
                let more = match files.len() {
                    1 => String::new(),
                    n => format!(", and {} more", n - 1),
                };
                format!("{from} -> {to}  ({}{more})", files[0])
            })
            .collect();
        grouped.push(Cycle {
            modules: names.iter().map(|name| (*name).to_owned()).collect(),
            edges: inner,
        });
    }
    grouped
}

/// Modules that hold a crate folded into their host, as `(crate, module)`.
///
/// The folded tree is also measured as the crate it was, and its cycles count against
/// the host crate.
const FOLDED: &[(&str, &str)] = &[
    ("crates/chart", "indicator_session"),
    ("crates/drawings", "anchored"),
];

/// The cycles in one crate, given its directory.
fn measure_crate(crate_dir: &Path, crate_path: &str, unreadable: &mut Vec<String>) -> Vec<Cycle> {
    let src = crate_dir.join("src");
    let mut files: Vec<(String, String)> = Vec::new();
    collect_sources(&src, &src, &mut files, crate_path, unreadable);
    let mut cycles = components(&module_edges(&files, &format!("{crate_path}/src")));
    for (_, folded) in FOLDED.iter().filter(|(host, _)| *host == crate_path) {
        cycles.extend(components(&folded_edges(&files, crate_path, folded)));
    }
    cycles.sort_by(|a, b| a.modules.cmp(&b.modules));
    cycles
}

/// `module -> (target, file)` over the top-level modules of the tree under `dir`.
fn module_edges(
    files: &[(String, String)],
    dir: &str,
) -> BTreeMap<String, BTreeSet<(String, String)>> {
    let mut edges: BTreeMap<String, BTreeSet<(String, String)>> = BTreeMap::new();
    for (relative, source) in files {
        let Some(module) = module_of(relative) else {
            continue;
        };
        edges.entry(module.clone()).or_default();
        let production = production_source(source).join("\n");
        for target in use_targets(&production) {
            if target == module {
                continue;
            }
            edges
                .entry(module.clone())
                .or_default()
                .insert((target, format!("{dir}/{relative}")));
        }
    }
    edges
}

/// The same edges inside one folded module, named `<folded>::<submodule>`. Only
/// `use crate::<folded>::` and a direct child's `use super::` count; other imports name
/// a host module, which [`module_edges`] already sees.
fn folded_edges(
    files: &[(String, String)],
    crate_path: &str,
    folded: &str,
) -> BTreeMap<String, BTreeSet<(String, String)>> {
    let inner_prefix = format!("{folded}/");
    let inner_use = format!("use crate::{folded}::");
    let inside: Vec<(String, String)> = files
        .iter()
        .filter_map(|(relative, source)| {
            let inner = relative.strip_prefix(&inner_prefix)?;
            // Host imports are hidden first so they cannot alias a same-named submodule.
            let mut own = source.replace(&inner_use, "\u{1}");
            if !inner.contains('/') {
                own = own.replace("use super::", "\u{1}");
            }
            let own = own
                .replace("use crate::", "use host::")
                .replace('\u{1}', "use crate::");
            Some((inner.to_owned(), own))
        })
        .collect();
    module_edges(&inside, &format!("{crate_path}/src/{folded}"))
        .into_iter()
        .map(|(module, targets)| {
            let targets = targets
                .into_iter()
                .map(|(target, file)| (format!("{folded}::{target}"), file))
                .collect();
            (format!("{folded}::{module}"), targets)
        })
        .collect()
}

/// Every `.rs` file under `src`, as `(path relative to src, contents)`.
fn collect_sources(
    src: &Path,
    dir: &Path,
    out: &mut Vec<(String, String)>,
    crate_path: &str,
    unreadable: &mut Vec<String>,
) {
    let Ok(entries) = fs::read_dir(dir) else {
        // An unlistable directory is named, not skipped.
        unreadable.push(format!(
            "  {crate_path}: {} could not be listed — edges inside it were not measured",
            dir.display()
        ));
        return;
    };
    let mut paths: Vec<_> = entries.flatten().map(|entry| entry.path()).collect();
    paths.sort();
    for path in paths {
        if path.is_dir() {
            collect_sources(src, &path, out, crate_path, unreadable);
            continue;
        }
        if path.extension().and_then(|ext| ext.to_str()) != Some("rs") {
            continue;
        }
        let Ok(relative) = path.strip_prefix(src) else {
            continue;
        };
        let relative = relative.to_string_lossy().replace('\\', "/");
        match fs::read_to_string(&path) {
            Ok(source) => out.push((relative, source)),
            // Invalid UTF-8 is the encoding guard's finding; other read errors are named here.
            Err(e) => unreadable.push(format!("  {crate_path}/src/{relative}: unreadable: {e}")),
        }
    }
}

/// What every tracked path measures today, summed, for [`crate::report`]. An error
/// rather than a smaller total when the walk missed anything.
pub fn measured(root: &Path) -> Result<usize, ratchet::Unmeasured> {
    let found = measure(root);
    ratchet::complete_total(&found.counts, &found.unreadable)
}

/// Cycle counts for every crate in the workspace, sorted by crate path.
pub fn measure(root: &Path) -> Measured {
    let mut found = Measured {
        counts: Vec::new(),
        cycles: BTreeMap::new(),
        unreadable: Vec::new(),
    };
    let entries = match fs::read_dir(root.join("crates")) {
        Ok(entries) => entries,
        // Named, not empty: an empty measurement is zero cycles.
        Err(e) => {
            found
                .unreadable
                .push(format!("  crates/: directory could not be listed: {e}"));
            return found;
        }
    };
    let mut dirs: Vec<_> = entries.flatten().map(|entry| entry.path()).collect();
    dirs.sort();
    for dir in dirs {
        if !dir.join("src").is_dir() {
            continue;
        }
        let name = dir.file_name().unwrap_or_default().to_string_lossy();
        let crate_path = format!("crates/{name}");
        let cycles = measure_crate(&dir, &crate_path, &mut found.unreadable);
        found.counts.push((crate_path.clone(), cycles.len()));
        found.cycles.insert(crate_path, cycles);
    }
    found.counts.sort();
    found
}

/// The findings for one crate: the ratchet's verdict and the components behind it. The
/// detail lines carry the same remedy, so it prints once.
fn detailed(found: &Measured, path: &str, verdict: Option<Finding>) -> Vec<Finding> {
    let Some(verdict) = verdict else {
        return Vec::new();
    };
    let remedy = verdict.remedy;
    let mut out = vec![verdict];
    for cycle in found.cycles.get(path).into_iter().flatten() {
        out.push(Finding::new(
            format!("    {}", cycle.modules.join(" <-> ")),
            remedy,
        ));
        out.extend(
            cycle
                .edges
                .iter()
                .map(|edge| Finding::new(format!("      {edge}"), remedy)),
        );
    }
    out
}

/// What the budget counts outside the baseline: nothing.
///
/// Nothing can hide below a threshold of zero, so this passes `0` like [`crate::size`],
/// and a new cycle reports once, not as both a crate and a budget finding.
const UNRECORDED: usize = 0;

/// Every way the recorded baseline and the module graph disagree.
pub fn check(root: &Path) -> Vec<Finding> {
    let sources = root.join("crates");
    if !sources.is_dir() {
        // An unreadable `crates/` measures empty and would report every entry stale.
        return vec![Finding::new(
            format!(
                "  {} is not a readable directory — there is nothing to measure, and every \
                 baseline entry would otherwise be reported stale",
                sources.display()
            ),
            BASELINE_REMEDY,
        )];
    }
    let recorded = match POLICY.baseline(root) {
        Ok(recorded) => recorded,
        Err(problem) => return vec![POLICY.unparsed(&problem)],
    };
    let found = measure(root);
    let mut violations: Vec<Finding> = found
        .unreadable
        .iter()
        .map(|line| Finding::new(line.clone(), BASELINE_REMEDY))
        .collect();
    for (path, count) in &found.counts {
        violations.extend(detailed(
            &found,
            path,
            POLICY.verdict(recorded.entry(path), path, *count),
        ));
    }
    violations.extend(POLICY.budget_verdict(&recorded, UNRECORDED));
    violations.extend(
        recorded
            .entries
            .iter()
            .filter(|entry| !found.counts.iter().any(|(path, _)| path == &entry.path))
            .map(|entry| POLICY.stale(&entry.path)),
    );
    violations
}

/// The same verdict for the crate one edited file belongs to; the edit-time hook calls
/// it. A cycle is a property of the graph, so the unit is the crate, not the file.
pub fn check_file(root: &Path, relative: &str) -> Vec<Finding> {
    // The whole scan, not just the budget: lowering an entry below the real count is the
    // edit that matters here.
    if POLICY.owns(relative) {
        return check(root);
    }
    let Some(crate_name) = crate_of(relative) else {
        return Vec::new();
    };
    let recorded = match POLICY.baseline(root) {
        Ok(recorded) => recorded,
        Err(problem) => return vec![POLICY.unparsed(&problem)],
    };
    let crate_path = format!("crates/{crate_name}");
    let mut found = Measured {
        counts: Vec::new(),
        cycles: BTreeMap::new(),
        unreadable: Vec::new(),
    };
    let cycles = measure_crate(
        &root.join("crates").join(&crate_name),
        &crate_path,
        &mut found.unreadable,
    );
    let count = cycles.len();
    found.cycles.insert(crate_path.clone(), cycles);
    let mut violations: Vec<Finding> = found
        .unreadable
        .iter()
        .map(|line| Finding::new(line.clone(), BASELINE_REMEDY))
        .collect();
    violations.extend(detailed(
        &found,
        &crate_path,
        POLICY.verdict(recorded.entry(&crate_path), &crate_path, count),
    ));
    violations
}

/// The crate a workspace-relative path belongs to, if it is Rust source this guard measures.
fn crate_of(relative: &str) -> Option<String> {
    let rest = relative.strip_prefix("crates/")?;
    let (name, inside) = rest.split_once('/')?;
    let inside = inside.strip_prefix("src/")?;
    if !inside.ends_with(".rs") {
        return None;
    }
    Some(name.to_owned())
}

/// Lower any entry whose crate now has fewer cycles than it is signed for.
pub fn tighten(root: &Path) -> Result<Vec<String>, GuardError> {
    let found = measure(root);
    POLICY.tighten(root, &found.counts, UNRECORDED)
}

#[cfg(test)]
#[path = "cycle_tests.rs"]
mod cycle_tests;
