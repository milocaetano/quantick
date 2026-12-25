//! The repository's health numbers, as one stable text table.
//!
//! [`render`] returns a `label<TAB>value` table with one line per number, in a fixed order, with no
//! timestamps and no absolute paths, so `diff` between a report taken before a merge and one taken
//! after is the report of what the merge changed.
//!
//! Nothing in this module decides for itself what "production" means: it walks with
//! [`size::measure`] and strips test items with [`size::production_source`], so its totals agree
//! with the guards that ration them.
//!
//! It measures and enforces nothing; the ratchet rows only repeat what the guards enforce
//! elsewhere. A number that earns a ceiling earns it in a guard, never here.

use std::fmt::Write as _;
use std::fs;
use std::path::Path;

use crate::{graph, headless, size};

/// How many of the largest production files the report names: roughly where this repository's tail
/// flattens.
pub const LARGEST_FILES: usize = 8;

/// The substrings counted per production line, each with the label it is
/// reported under.
///
/// One table, so every site is counted over the same set of files.
///
/// Each needle is spelled in two halves so this table cannot match itself: the scan walks every
/// production file in the workspace, this one included.
pub const SITES: [(&str, &str); 2] = [
    ("site.allow", concat!("#[all", "ow(")),
    ("site.process_id", concat!("process:", ":id()")),
];

/// How many times each entry of [`SITES`] occurs in one file's production
/// source, in that order.
///
/// These counts see production source only, so a `process::id()` a test module opens a scratch
/// directory with is *not* a site the repository still carries. Public so a fixture can pin that.
pub fn site_counts(production: &[&str]) -> Vec<usize> {
    SITES
        .iter()
        .map(|(_, needle)| {
            production
                .iter()
                .map(|line| line.matches(needle).count())
                .sum()
        })
        .collect()
}

/// The site counted over the *whole* file: `#[cfg(test)]` is exactly what
/// [`size::production_source`] strips, and the row says how many production files still carry their
/// tests inside them.
///
/// Spelled in halves for the reason [`SITES`] gives.
const TEST_MODULE_SITE: &str = concat!("#[cfg(te", "st)]");

/// The crate whose share of the workspace the report prints.
const TRUNK_CRATE: &str = "ui-egui";

/// The whole report, ready to print.
///
/// Deterministic: every section sorts before it prints, the only paths are workspace-relative with
/// forward slashes, and nothing here reads a clock, an environment variable or a random number.
/// `report_is_byte_identical_across_runs` pins that two calls against the same tree return equal
/// tables.
pub fn render(root: &Path) -> Rendered {
    let sizes = size::measure(root);
    let scanned = Scan::of(root, &sizes.counts);

    let mut out = String::new();
    crates_section(&mut out, &sizes.counts);
    largest_files_section(&mut out, &sizes.counts);
    let failures = ratchets_section(&mut out, root);
    sites_section(&mut out, &scanned);
    // The architecture invariants as numbers a merge can be diffed on: how wide and deep the graph
    // is, and whether the headless rule holds.
    row(&mut out, "graph.edges", graph::edges(root));
    row(&mut out, "graph.max_depth", graph::max_depth(root));
    // The count, then the list: which crates have one consumer, and who.
    let single = graph::single_consumers(root);
    row(&mut out, "graph.single_consumer", single.len());
    for (krate, consumer) in &single {
        row(&mut out, format!("single_consumer.{krate}"), consumer);
    }
    row(&mut out, "headless.findings", headless::findings(root));
    row(&mut out, "scan.unreadable", sizes.unreadable.len());
    row(&mut out, "scan.undecodable", sizes.undecodable.len());
    row(&mut out, "scan.blind", sizes.blind.len());
    row(&mut out, "scan.failed", failures.len());
    Rendered {
        table: out,
        failures,
    }
}

/// The report, and every ratchet measurement it could not take.
pub struct Rendered {
    /// The `label<TAB>value` table.
    pub table: String,
    /// One reason per ratchet whose walk failed, in registry order, each opening with the ratchet's
    /// name. Kept out of the table because a reason carries operating-system text and absolute
    /// paths, which would break the byte-identical property; the table carries the count, as
    /// `scan.failed`, and `failed` in place of each missing number.
    pub failures: Vec<String>,
}

/// One `label<TAB>value` line: the single owner of the report's shape.
fn row(out: &mut String, label: impl AsRef<str>, value: impl std::fmt::Display) {
    let _ = writeln!(out, "{}\t{value}", label.as_ref());
}

/// The crate a workspace-relative path belongs to: the directory immediately
/// under `crates/`, which is how both baselines already spell paths.
fn crate_of(path: &str) -> Option<&str> {
    path.strip_prefix("crates/")?.split('/').next()
}

/// Production lines per crate, the workspace total, and the trunk's share.
///
/// The percentage is integer arithmetic on purpose: the last digit of a fraction could wobble
/// between runs.
fn crates_section(out: &mut String, counts: &[(String, usize)]) {
    let mut per_crate: Vec<(&str, usize)> = Vec::new();
    for (path, lines) in counts {
        let Some(name) = crate_of(path) else { continue };
        match per_crate.iter_mut().find(|(known, _)| *known == name) {
            Some((_, total)) => *total += lines,
            None => per_crate.push((name, *lines)),
        }
    }
    per_crate.sort();
    for (name, lines) in &per_crate {
        row(out, format!("crate.lines.{name}"), lines);
    }
    let total: usize = per_crate.iter().map(|(_, lines)| lines).sum();
    let trunk = per_crate
        .iter()
        .find(|(name, _)| *name == TRUNK_CRATE)
        .map_or(0, |(_, lines)| *lines);
    row(out, "crate.lines.total", total);
    // A zero total is an unreadable `crates/`, which `render` also reports as `scan.blind`;
    // printing 0 rather than dividing keeps the report from panicking on it.
    let share = (trunk * 100).checked_div(total).unwrap_or(0);
    row(out, format!("crate.lines.{TRUNK_CRATE}_percent"), share);
}

/// The [`LARGEST_FILES`] biggest production files.
///
/// Selected by line count, then printed by path, so one file overtaking another does not rewrite
/// every line between them in a diff.
fn largest_files_section(out: &mut String, counts: &[(String, usize)]) {
    let mut ranked: Vec<&(String, usize)> = counts.iter().collect();
    ranked.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    let mut largest: Vec<&(String, usize)> = ranked.into_iter().take(LARGEST_FILES).collect();
    largest.sort();
    for (path, lines) in largest {
        row(out, format!("file.largest.{path}"), lines);
    }
}

/// Each ratchet's signed `!budget`, the recorded ceilings it caps, and what
/// the files it tracks weigh today.
///
/// Three numbers, because the budget caps the *recorded* total and not the measured one: the gap
/// between recorded and measured is what `--tighten` can write off.
///
/// The registry is the only list, so a ratchet added to [`crate::GUARDS`] appears here without an
/// edit.
///
/// Returns the reason for every measurement that failed. Such a row reads `failed`, never a number:
/// `0` is the one value that looks best.
fn ratchets_section(out: &mut String, root: &Path) -> Vec<String> {
    let mut failures = Vec::new();
    for ratchet in crate::ratchets() {
        let name = ratchet.name;
        match ratchet.policy.baseline(root) {
            Ok(baseline) => {
                match &baseline.budget {
                    Some(budget) => row(out, format!("ratchet.{name}.budget"), budget.allowed),
                    // Not silently zero: a missing directive is a cap that stopped existing, and a
                    // `0` would read as a ratchet holding the line.
                    None => row(out, format!("ratchet.{name}.budget"), "absent"),
                }
                row(out, format!("ratchet.{name}.recorded"), baseline.recorded());
            }
            // The report describes the tree and does not fail on it; the guards already turn an
            // unparsable baseline into a finding with a remedy.
            Err(_) => {
                row(out, format!("ratchet.{name}.budget"), "unparsed");
                row(out, format!("ratchet.{name}.recorded"), "unparsed");
            }
        }
        let label = format!("ratchet.{name}.measured");
        match (ratchet.measured)(root) {
            Ok(total) => row(out, label, total),
            Err(reason) => {
                row(out, label, "failed");
                failures.push(format!("{name}: {reason}"));
            }
        }
    }
    failures
}

/// The counted sites, in the fixed order [`SITES`] lists them.
fn sites_section(out: &mut String, scanned: &Scan) {
    for ((label, _), count) in SITES.iter().zip(&scanned.sites) {
        row(out, *label, count);
    }
    row(out, "site.cfg_test", scanned.test_modules);
}

/// Everything the report reads out of file *contents*, gathered in one pass.
///
/// The paths come from [`size::measure`], so this never decides for itself which files are in
/// scope.
struct Scan {
    /// One count per entry of [`SITES`], in the same order.
    sites: Vec<usize>,
    /// `#[cfg(test)]` occurrences in files that are not themselves test files.
    test_modules: usize,
}

impl Scan {
    fn of(root: &Path, counts: &[(String, usize)]) -> Self {
        let mut scan = Scan {
            sites: vec![0; SITES.len()],
            test_modules: 0,
        };
        for (path, _) in counts {
            // A file the walk measured and this pass cannot read is left out rather than guessed
            // at; `render` prints `size::measure`'s count of those as `scan.unreadable`.
            let Ok(source) = fs::read_to_string(root.join(path)) else {
                continue;
            };
            // `size`'s walk already drops `tests/`, `tests.rs` and
            // `*_tests.rs`, so every path here is a production file.
            scan.test_modules += source.matches(TEST_MODULE_SITE).count();
            let production = size::production_source(&source);
            for (total, found) in scan.sites.iter_mut().zip(site_counts(&production)) {
                *total += found;
            }
        }
        scan
    }
}
