//! Guard against module cycles inside a crate: a ban, like [`crate::size`].
//!
//! `CLAUDE.md` states the dependency rule one level up — `app` → `pine` →
//! `indicators` → `engine`, never a reverse edge — and cargo enforces it,
//! because a cycle between crates does not compile. Inside a crate nothing
//! enforces anything: `paper_report` may import from `paper_trading` while
//! `paper_trading` imports back, and the build is green.
//!
//! It happened twice in three days. PR #285 broke an `app`/`pane`/`tab`
//! cycle by hand. PR #282 — a well-reviewed refactor that split the paper
//! surfaces in two — welded `paper_report` and `paper_trading` together in
//! the same week, and nothing in the repository saw it: not fmt, not
//! clippy, not the build, not the suite, not two rounds of review. It was
//! found by someone drawing the graph months after the fact, which is the
//! most expensive moment to find it and the reason this file exists.
//!
//! # What a cycle costs
//!
//! Two modules in a cycle are one module with a comment between them. They
//! cannot be read apart, moved apart, or tested apart — a fixture for one
//! links the other — and the trunk-shrinking work `size` rations depends
//! on being able to lift a surface out to its own file. A cycle is the
//! edit that quietly makes the next extraction impossible.
//!
//! # What is measured
//!
//! One node per **top-level module** of a crate: `control::gateway` counts
//! as `control`, because that is the granularity a crate root declares its
//! modules at and the granularity the rule is stated at.
//!
//! One edge per **`use crate::` statement** in production code, from the
//! module the file belongs to, to the first path segment after `crate::`.
//! Deliberately not every inline `crate::foo::bar` path: a doc comment
//! linking `[`size`](crate::size)` is not a dependency, and counting those
//! reports this very crate as a three-way cycle on the day it ships. A
//! guard whose first output is a false positive is a guard that gets
//! switched off.
//!
//! Test code is not measured, for [`crate::size`]'s reason and through
//! [`crate::size::production_source`], the same function: a test module
//! reaching for a fixture is not the defect, and a guard that fired on one
//! would teach authors to write fewer tests.
//!
//! Root files (`lib.rs`, `main.rs`) are skipped. A `crate::` path always
//! begins with a top-level module name, so the root has no incoming edges
//! and can never sit inside a cycle.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::Path;

use crate::Finding;
use crate::size::production_source;

/// What the guard asks for when a crate has a cycle. There is no exception
/// list: breaking a cycle is the only way through.
pub const REMEDY: &str = "A module cycle is two modules welded into one: neither can be read, moved or tested \
     without the other, and the next extraction out of the trunk is blocked by it. Break it \
     by moving what they share *down* into a module below both — `plot_area` came out of \
     `pane`, `paper_chrome` out of `paper_trading` — and not by re-exporting one from the \
     other, which hides the edge without removing it.";

/// What the guard asks for when a crate could not be walked whole.
pub const UNMEASURED_REMEDY: &str = "A path under crates/ could not be listed or read, so module cycles were \
     not checked there. Fix the path the finding names. Until then the guard is not reporting \
     a clean tree; it is reporting that it could not look.";

/// One strongly connected component larger than a single module: the
/// modules welded together, and the `use crate::` statements that weld
/// them.
#[derive(Debug, PartialEq, Eq)]
pub struct Cycle {
    /// The modules in the component, sorted.
    pub modules: Vec<String>,
    /// One `from -> to  (file, and N more)` line per edge inside the
    /// component, sorted. The finding names these rather than only the
    /// modules: "app, control and surfaces are a cycle" is a fact, and
    /// "control -> app  (control/actions.rs, and 20 more)" is the line to
    /// open.
    pub edges: Vec<String>,
}

/// What a walk of `crates/` found.
pub struct Measured {
    /// The cycles in each crate, by crate path (`crates/ui-egui`).
    pub cycles: BTreeMap<String, Vec<Cycle>>,
    /// Files that exist and could not be read. Reported rather than
    /// skipped, for [`crate::size`]'s reason: a file the guard could not
    /// open is not a file it has cleared, and an edge it never saw is a
    /// cycle it never found.
    pub unreadable: Vec<String>,
}

/// The module a source file belongs to, given its path relative to the
/// crate's `src/`, or `None` for a file this guard does not measure.
///
/// `None` covers the crate root, whose modules cannot be named from
/// `crate::`, and test trees, which are not production code.
pub fn module_of(relative: &str) -> Option<String> {
    if relative == "lib.rs" || relative == "main.rs" {
        return None;
    }
    let mut segments = relative.split('/');
    let head = segments.next()?;
    // A `tests/` directory anywhere below `src/`, and the `tests.rs` and
    // `*_tests.rs` files a test module moved out of its host lands in. All
    // are `#[cfg(test)]` modules; none ships.
    let file = relative.rsplit('/').next().unwrap_or(relative);
    if relative.split('/').any(|segment| segment == "tests")
        || file == "tests.rs"
        || file.ends_with("_tests.rs")
    {
        return None;
    }
    Some(head.strip_suffix(".rs").unwrap_or(head).to_owned())
}

/// The first path segment of every `use crate::…` statement in a source
/// file, in order, with duplicates kept so a caller can count them.
///
/// A statement, not a substring: a scan position is only ever the start of
/// a statement — the beginning of a line, or whatever follows a `;` on one
/// that already began with a `use` — so `crate::` inside a doc comment or a
/// string is never mistaken for an import. From there it reads the use-tree
/// across however many lines it spans, which is why the parse is written by
/// hand rather than by line.
///
/// Grouped imports are the whole reason it is not a regular expression:
/// `use crate::{app::QuantickApp, tab::Tab};` is two edges, and
/// `use crate::pane::{Pane, Split};` is one. The parser tracks, per brace
/// level, whether the next identifier is still the head of its path.
///
/// Two statements on one line are two edges. `rustfmt` splits them and
/// `cargo fmt --check` gates CI, so the repository has none today — but a
/// guard that reads only the first is silently wrong, and being silently
/// wrong is the one thing this guard may not be. Its whole claim is that a
/// clean run means clean.
pub fn use_targets(source: &str) -> Vec<String> {
    let lines: Vec<&str> = source.lines().collect();
    let mut targets = Vec::new();
    for (index, line) in lines.iter().enumerate() {
        let mut cursor = code(line);
        while let Some(rest) = statement(cursor) {
            // A use tree may span lines. Rebuilding the tail from the line
            // list rather than indexing into `source` keeps the parse
            // correct on a file with CRLF endings, where `str::lines` has
            // already dropped a byte the offsets would still have counted.
            let mut tail = String::from(rest);
            let mut next = index + 1;
            while !tail.contains(';') && next < lines.len() {
                tail.push('\n');
                tail.push_str(code(lines[next]));
                next += 1;
            }
            let consumed = read_use_tree(&tail, &mut targets);
            // Past the end of this line means the statement ran on into the
            // ones already folded into `tail`; there is nothing left here.
            // Otherwise step over the `;` the parser stopped on and look for
            // another statement beside it.
            let Some(remainder) = rest.get(consumed + 1..) else {
                break;
            };
            cursor = remainder;
        }
    }
    targets
}

/// The part of a line that is code: everything before a `//`.
///
/// A `use` path can never contain `//`, so this cannot truncate a real
/// import. It exists so that a comment beside or inside a use tree —
/// `use crate::{a, // b, c` — cannot contribute `b` as a module.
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

/// Read one use-tree, starting immediately after `crate::`, pushing the
/// head segment of every path it names.
///
/// Returns the byte offset it stopped at — the terminating `;`, or the end
/// of the text — so the caller can look for a second statement beside the
/// first.
fn read_use_tree(rest: &str, targets: &mut Vec<String>) -> usize {
    // Per brace level: whether identifiers at this level are path heads
    // (`crate::{a, b}` — yes; `a::{X, Y}` — no), and whether the next
    // identifier is still the first of its path.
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
/// `edges` is `module -> (target, file)`, already restricted to modules the
/// crate actually has.
///
/// The components come from a reachability closure rather than from
/// Tarjan's algorithm, and that is a deliberate trade. A crate here has at
/// most a hundred modules, so the closure is a few million bit operations —
/// unmeasurable beside reading the files — and in exchange the grouping is
/// three obvious loops that a reviewer can check by reading, in a guard
/// whose whole value is that its findings are believed.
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
    // Warshall: `via` is the module a path is allowed to pass through.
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
        // One line per *edge of the graph*, not per import statement. The
        // `app`/`surfaces`/`control` component has twenty-one files naming
        // `crate::app`, and printing all of them buries the two edges that
        // actually close the loop under a list of the obvious one. The
        // representative file is the first in path order, with the rest
        // counted so nobody reads the line as "this is the only place".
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
/// One node per top-level module makes the whole folded tree a single node,
/// and every `use crate::<module>::x` inside it a self-edge. So the tree is
/// also measured as the crate it was: its submodules are the nodes, its
/// `use crate::<module>::` imports the edges, and its cycles count against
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

/// `module -> (target, file)` over the top-level modules of the tree whose
/// files sit, relative, under `dir`.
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

/// The same edges inside one folded module, named `<folded>::<submodule>`.
/// Only `use crate::<folded>::` imports count, and a direct child's
/// `use super::`, which names a sibling: any other `use crate::` names a host
/// module, which [`module_edges`] already sees.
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
            // Host imports are hidden first so they cannot alias a
            // submodule of the same name (`wire::session` beside `session`).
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
        // A directory the guard cannot list is edges it never saw. Named
        // rather than skipped: silence here is indistinguishable from clean.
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
            // Not valid UTF-8 is the encoding guard's finding, not this
            // one's; unreadable for any other reason is still an unseen
            // edge, and both are named here rather than passed over.
            Err(e) => unreadable.push(format!("  {crate_path}/src/{relative}: unreadable: {e}")),
        }
    }
}

/// The cycles in every crate of the workspace, by crate path.
pub fn measure(root: &Path) -> Measured {
    let mut found = Measured {
        cycles: BTreeMap::new(),
        unreadable: Vec::new(),
    };
    let entries = match fs::read_dir(root.join("crates")) {
        Ok(entries) => entries,
        // Named rather than returned empty: an empty measurement is zero
        // cycles, which is the best answer this guard can print.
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
        found.cycles.insert(crate_path, cycles);
    }
    found
}

/// The findings for one crate: a verdict line naming the count, then the
/// components behind it. Every line carries [`REMEDY`], so
/// [`crate::remedies`] prints the instruction once however many cycles a
/// crate has.
fn detailed(path: &str, cycles: &[Cycle]) -> Vec<Finding> {
    if cycles.is_empty() {
        return Vec::new();
    }
    let mut out = vec![Finding::new(
        format!("  {path}: {} module cycle(s), allowed 0", cycles.len()),
        REMEDY,
    )];
    for cycle in cycles {
        out.push(Finding::new(
            format!("    {}", cycle.modules.join(" <-> ")),
            REMEDY,
        ));
        out.extend(
            cycle
                .edges
                .iter()
                .map(|edge| Finding::new(format!("      {edge}"), REMEDY)),
        );
    }
    out
}

/// Every module cycle in the workspace, and every path the walk could not read.
pub fn check(root: &Path) -> Vec<Finding> {
    let sources = root.join("crates");
    if !sources.is_dir() {
        return vec![Finding::new(
            format!(
                "  {} is not a readable directory — there is nothing to measure",
                sources.display()
            ),
            UNMEASURED_REMEDY,
        )];
    }
    let found = measure(root);
    let mut violations: Vec<Finding> = found
        .unreadable
        .iter()
        .map(|line| Finding::new(line.clone(), UNMEASURED_REMEDY))
        .collect();
    for (path, cycles) in &found.cycles {
        violations.extend(detailed(path, cycles));
    }
    violations
}

/// The same verdict for the crate one edited file belongs to — what the
/// edit-time hook calls after a write.
///
/// A single file cannot answer this question the way it answers a line
/// count: a cycle is a property of the graph, and the edge an edit adds
/// closes a loop through modules the file never mentions. So the unit here
/// is the crate, which is a few dozen small reads rather than a walk of the
/// workspace.
pub fn check_file(root: &Path, relative: &str) -> Vec<Finding> {
    let Some(crate_name) = crate_of(relative) else {
        return Vec::new();
    };
    let crate_path = format!("crates/{crate_name}");
    let mut unreadable = Vec::new();
    let cycles = measure_crate(
        &root.join("crates").join(&crate_name),
        &crate_path,
        &mut unreadable,
    );
    let mut violations: Vec<Finding> = unreadable
        .into_iter()
        .map(|line| Finding::new(line, UNMEASURED_REMEDY))
        .collect();
    violations.extend(detailed(&crate_path, &cycles));
    violations
}

/// The crate a workspace-relative path belongs to, if it is Rust source
/// this guard measures.
fn crate_of(relative: &str) -> Option<String> {
    let rest = relative.strip_prefix("crates/")?;
    let (name, inside) = rest.split_once('/')?;
    let inside = inside.strip_prefix("src/")?;
    if !inside.ends_with(".rs") {
        return None;
    }
    Some(name.to_owned())
}

#[cfg(test)]
#[path = "cycle_tests.rs"]
mod cycle_tests;
