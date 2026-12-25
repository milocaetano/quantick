//! Guard against module cycles inside a crate: a ban, like [`crate::size`].
//!
//! Cargo refuses a cycle between crates; nothing refuses one between the modules of a crate, and
//! two modules in a cycle cannot be read, moved or tested apart, so neither can be extracted.
//!
//! # What is measured
//!
//! One node per **top-level module** of a crate: `control::gateway` counts as `control`, the
//! granularity a crate root declares its modules at. A crate folded into its host is also measured
//! as the crate it was (`FOLDED`).
//!
//! One edge per **`use crate::` statement** in production code, from the module the file belongs
//! to, to the first path segment after `crate::`. Not every inline `crate::foo::bar` path: a doc
//! comment linking `[`size`](crate::size)` is not a dependency.
//!
//! Test code is not measured, through [`crate::size::production_source`]: a test module reaching
//! for a fixture is not the defect.
//!
//! Root files (`lib.rs`, `main.rs`) are skipped. A `crate::` path always begins with a top-level
//! module name, so the root has no incoming edges and can never sit inside a cycle.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::Path;

use crate::Finding;
use crate::lex;
use crate::size::production_source;
use crate::walk::{self, Links, Missed};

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
    /// One `from -> to  (file, and N more)` line per edge inside the component, sorted: the lines
    /// to open.
    pub edges: Vec<String>,
}

/// What a walk of `crates/` found.
pub struct Measured {
    /// The cycles in each crate, by crate path (`crates/ui-egui`).
    pub cycles: BTreeMap<String, Vec<Cycle>>,
    /// Files that exist and could not be read. Reported rather than skipped: an edge the guard
    /// never saw is a cycle it never found.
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
    // Test modules are `#[cfg(test)]`; none ships.
    if lex::is_test_file(relative) {
        return None;
    }
    Some(head.strip_suffix(".rs").unwrap_or(head).to_owned())
}

/// The first path segment of every `use crate::…` statement in a source
/// file, in order, with duplicates kept so a caller can count them.
///
/// A statement, not a substring: a scan position is only ever the start of a statement — the
/// beginning of a line, or whatever follows a `;` on one that already began with a `use` — so
/// `crate::` inside a doc comment or a string is never mistaken for an import. From there it reads
/// the use-tree across however many lines it spans.
///
/// Grouped imports count per path head: `use crate::{app::QuantickApp, tab::Tab};` is two edges,
/// and `use crate::pane::{Pane, Split};` is one. The parser tracks, per brace level, whether the
/// next identifier is still the head of its path. Two statements on one line are two edges.
pub fn use_targets(source: &str) -> Vec<String> {
    let lines: Vec<&str> = source.lines().collect();
    let mut targets = Vec::new();
    for (index, line) in lines.iter().enumerate() {
        let mut cursor = code(line);
        while let Some(rest) = statement(cursor) {
            // A use tree may span lines. Rebuilt from the line list rather than indexed into
            // `source`, whose offsets would count the `\r` that `str::lines` drops from a CRLF
            // file.
            let mut tail = String::from(rest);
            let mut next = index + 1;
            while !tail.contains(';') && next < lines.len() {
                tail.push('\n');
                tail.push_str(code(lines[next]));
                next += 1;
            }
            let consumed = read_use_tree(&tail, &mut targets);
            // Past the end of this line means the statement ran on into the lines already folded
            // into `tail`. Otherwise step over the `;` the parser stopped on and look for another
            // statement beside it.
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
/// A `use` path can never contain `//`, so this cannot truncate a real import. It keeps a comment
/// beside or inside a use tree, `use crate::{a, // b, c`, from contributing `b` as a module.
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
/// The components come from a reachability closure rather than Tarjan's algorithm: a crate has at
/// most about a hundred modules, so the cost is negligible and the grouping can be checked by
/// reading.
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
        // One line per *edge of the graph*, not per import statement: the file named is the first
        // in path order, with the rest counted, so nobody reads the line as "this is the only
        // place".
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

/// The cycles in one crate, given its workspace-relative directory.
fn measure_crate(root: &Path, crate_path: &str, unreadable: &mut Vec<String>) -> Vec<Cycle> {
    let files = collect_sources(root, crate_path, unreadable);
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

/// Every `.rs` file under a crate's `src/`, as `(path relative to src,
/// contents)`.
fn collect_sources(
    root: &Path,
    crate_path: &str,
    unreadable: &mut Vec<String>,
) -> Vec<(String, String)> {
    let src = format!("{crate_path}/src");
    let rust = |path: &str| path.ends_with(".rs");
    let listing = walk::files(root, &src, Links::Follow, &|_| true, &rust);
    // A directory the guard cannot list is edges it never saw, so it is named rather than skipped.
    unreadable.extend(listing.missed.iter().map(Missed::line));
    let mut out = Vec::new();
    for path in listing.files {
        match fs::read_to_string(root.join(&path)) {
            Ok(source) => out.push((path[src.len() + 1..].to_owned(), source)),
            // Not valid UTF-8 is the encoding guard's finding too, but an unseen edge either way,
            // so both are named here.
            Err(e) => unreadable.push(Missed::unread(&path, &e).line()),
        }
    }
    out
}

/// The cycles in every crate of the workspace, by crate path.
pub fn measure(root: &Path) -> Measured {
    // Named rather than returned empty: an empty measurement reads as zero cycles.
    let (crates, missed) = walk::folders(root, "crates");
    let mut found = Measured {
        cycles: BTreeMap::new(),
        unreadable: missed.iter().map(Missed::line).collect(),
    };
    for crate_path in crates {
        if matches!(root.join(&crate_path).join("src").try_exists(), Ok(false)) {
            continue;
        }
        let cycles = measure_crate(root, &crate_path, &mut found.unreadable);
        found.cycles.insert(crate_path, cycles);
    }
    found
}

/// The findings for one crate: a verdict line naming the count, then the components behind it.
/// Every line carries [`REMEDY`], which [`crate::remedies`] prints once.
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
/// The unit is the whole crate, not the file: the edge an edit adds can close a loop through
/// modules the file never mentions.
pub fn check_file(root: &Path, relative: &str) -> Vec<Finding> {
    let Some(crate_name) = crate_of(relative) else {
        return Vec::new();
    };
    let crate_path = format!("crates/{crate_name}");
    let mut unreadable = Vec::new();
    let cycles = measure_crate(root, &crate_path, &mut unreadable);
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
