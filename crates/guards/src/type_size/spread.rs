//! How many files one type's inherent `impl` blocks may span, rationed.
//!
//! The size ratchet caps a file and cannot see a type: one more `impl ChartPane { … }` in one more file keeps every file small while the type grows without bound. For every crate over [`QUALIFYING_LINES`] production lines, each type is counted by the distinct production files that hold an inherent `impl` of it, and the widest count must stay at or under the one signed ceiling, [`LABEL`] in [`BASELINE_FILE`], on the shared [`Policy`]. Every type over the ceiling is its own finding. The slack is zero: a spread that falls is a finding until `--tighten` writes the new ceiling.
//!
//! # What is counted
//!
//! The per-file definition is `lex`'s: test files and `#[cfg(test)]` items are out, a crate's production lines are its non-blank code lines once comments and literals are blanked, and an inherent impl is an `impl` at the start of a line whose header holds no `for`. Trait impls are not counted (implementing a trait in the module that needs it is a port), nor is `impl Trait` in an argument or return type. The type is the header's last path segment with generics, `&`, `mut` and `dyn` stripped, so `impl dyn Port` counts as `Port`.
//!
//! A type is keyed by its name and declaring file, as `type_spreads` resolves it, so two same-named types stay two. A crate is the directory under `crates/`, or the nearest nested directory holding its own `Cargo.toml`, keyed by that directory and named by its leaf. The corpus in `crates/guards/tests/fixtures/type_size/` pins the per-file definition through its `expected.tsv`.
//!
//! The edit-time [`check_file`] answers with the whole-tree verdict restricted to the edited file's crate, so the hook and CI cannot disagree.
//!
//! # Which type an impl is of
//!
//! A name alone is not a type: every module may hold a private `State`. An impl belongs to the nearest declaration (`struct`, `enum`, `union` or `trait`) of its name in its own file or an ancestor module's file, the scope a child module reaches through `super`. The ancestors are read off the path: for each directory up to `crates/`, its `<dir>.rs`, `mod.rs`, `lib.rs` and `main.rs`.
//!
//! An impl whose name no such file declares (imported with `use`, or declared by a macro) is never dropped: it counts toward every declaration of that name some other impl resolved to, and toward the name alone when none did. A lexer cannot follow a `use`, so this can only over-count.
//!
//! Small crates are left out on purpose: a ceiling shared with every helper type of every small crate would be a number nobody can act on.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::Path;

use crate::Finding;
use crate::error::GuardError;
use crate::ratchet::{Baseline, Entry, Policy, Unmeasured};
use crate::size;

use super::{SOURCE, UNMEASURED_REMEDY, lex};

/// The one signed ceiling and its budget.
pub const BASELINE_FILE: &str = "crates/guards/impl-spread-baseline.txt";

/// The baseline entry holding the ceiling: the most files any one type's inherent impls may span in a qualifying crate.
pub const LABEL: &str = "impl-spread";

/// Production lines a crate must exceed before its types are counted.
pub const QUALIFYING_LINES: usize = 20_000;

/// The files that own their own directory's module.
const MODULE_FILES: [&str; 3] = ["mod.rs", "lib.rs", "main.rs"];

/// What the guard asks for when a type spans more files than the ceiling.
pub const REMEDY: &str = "A type whose inherent impl blocks span more files than the ceiling is \
    a hub split by file rather than by owner: every file holding a piece of it reaches into the \
    same private state, and the size ratchet cannot see that because each file stays small. Give \
    the new behaviour an owner type of its own, or a trait the type implements at a port in the \
    module that needs it, or fold the new impl into a file that already holds one. A deliberate \
    raise is a new file in crates/guards/impl-spread-baseline.d/ named for the branch, \
    `impl-spread +N` and `!budget +N` with a comment saying why, never an edit to the baseline. \
    A spread that fell needs no argument: `cargo run -p quantick-guards -- --tighten` writes the \
    new ceiling.";

/// What the guard asks for when the budget sits above the ceiling.
pub const BUDGET_SLACK_REMEDY: &str = "The impl-spread ceiling fell and the !budget has not caught \
    up. Nothing has to be argued: `cargo run -p quantick-guards -- --tighten` writes the new \
    total, and only ever downward.";

/// What the guard asks for when the baseline itself cannot be read as data.
pub const BASELINE_REMEDY: &str = "crates/guards/impl-spread-baseline.txt could not be read as \
    data, so no spread was checked. Every line is blank, a `#` comment, the one \
    `!budget <count>` directive, or `impl-spread <files>`. Fix the line the finding names.";

/// This guard's ratchet: the shared mechanism, with this guard's wording.
pub const POLICY: Policy = Policy {
    baseline_file: BASELINE_FILE,
    // Zero: with no entry, any qualifying type with an impl is unsigned.
    threshold: 0,
    // Zero both ways: one file is a design decision, not noise to absorb.
    slack: 0,
    budget_slack: 0,
    budget_headroom: 0,
    unit: "files holding one type's inherent impls",
    remedy: REMEDY,
    budget_remedy: REMEDY,
    budget_slack_remedy: BUDGET_SLACK_REMEDY,
    baseline_remedy: BASELINE_REMEDY,
};

/// One type of a qualifying crate and the production files holding its inherent impls.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Spread {
    /// The crate's directory, workspace-relative (`crates/ui-egui`), as `crate_of` finds it.
    pub krate: String,
    /// The type, by its last path segment.
    pub name: String,
    /// The file declaring it; `None` when no impl of the name resolved to a declaration.
    pub declared: Option<String>,
    pub files: Vec<String>,
}

impl Spread {
    /// `crate::Type`, the crate by its directory's leaf name, as findings name it.
    pub fn label(&self) -> String {
        let leaf = self.krate.rsplit('/').next().unwrap_or(&self.krate);
        format!("{leaf}::{}", self.name)
    }
}

/// What one type is counted under: its name and the file declaring it.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
struct TypeKey {
    name: String,
    declared: Option<String>,
}

/// What one production file contributes: the names it declares and the names of its inherent impls.
#[derive(Default)]
struct Parts {
    declares: BTreeSet<String>,
    impls: Vec<String>,
}

/// What one crate's production files add up to.
#[derive(Default)]
struct Tally {
    lines: usize,
    impls: BTreeMap<TypeKey, BTreeSet<String>>,
}

impl Tally {
    /// The widest spread this crate puts into the verdict: zero unless it is over [`QUALIFYING_LINES`].
    fn widest(&self) -> usize {
        if self.lines <= QUALIFYING_LINES {
            return 0;
        }
        self.impls.values().map(BTreeSet::len).max().unwrap_or(0)
    }
}

/// The crate directory a workspace-relative `.rs` path belongs to: the nearest directory below `crates/<name>/` holding a `Cargo.toml`, else `crates/<name>`.
/// `None` for a file directly under `crates/`.
fn crate_of(root: &Path, path: &str) -> Option<String> {
    let parts: Vec<&str> = path.strip_prefix(SOURCE)?.split('/').collect();
    if parts.len() < 2 {
        return None;
    }
    for depth in (2..parts.len()).rev() {
        let dir = format!("{SOURCE}{}", parts[..depth].join("/"));
        if root.join(&dir).join("Cargo.toml").is_file() {
            return Some(dir);
        }
    }
    Some(format!("{SOURCE}{}", parts[0]))
}

/// The files that could hold the modules above `path`'s, nearest first: for each directory up to `crates/`, its `<dir>.rs`, `mod.rs`, `lib.rs` and `main.rs`. A `mod.rs`, `lib.rs` or `main.rs` owns its own directory, so its first ancestor directory is the one above.
fn ancestor_files(path: &str) -> Vec<String> {
    let Some((mut directory, name)) = path.rsplit_once('/') else {
        return Vec::new();
    };
    if MODULE_FILES.contains(&name) {
        directory = directory.rsplit_once('/').map_or("", |(above, _)| above);
    }
    let mut found = Vec::new();
    while directory.contains('/') {
        found.push(format!("{directory}.rs"));
        found.extend(
            MODULE_FILES
                .iter()
                .map(|module| format!("{directory}/{module}")),
        );
        directory = directory.rsplit_once('/').map_or("", |(above, _)| above);
    }
    found
}

/// Every type of one crate and the files holding its inherent impls, by the rule the module doc states.
fn type_spreads(files: &BTreeMap<String, Parts>) -> BTreeMap<TypeKey, BTreeSet<String>> {
    let mut resolved: BTreeMap<TypeKey, BTreeSet<String>> = BTreeMap::new();
    let mut unresolved: BTreeMap<&str, BTreeSet<String>> = BTreeMap::new();
    for (path, parts) in files {
        for name in &parts.impls {
            let declares = |file: &String| {
                files
                    .get(file)
                    .is_some_and(|parts| parts.declares.contains(name))
            };
            let declared = std::iter::once(path.clone())
                .chain(ancestor_files(path))
                .find(declares);
            match declared {
                Some(declared) => resolved
                    .entry(TypeKey {
                        name: name.clone(),
                        declared: Some(declared),
                    })
                    .or_default(),
                None => unresolved.entry(name).or_default(),
            }
            .insert(path.clone());
        }
    }
    for (key, rels) in &mut resolved {
        rels.extend(
            unresolved
                .get(key.name.as_str())
                .into_iter()
                .flatten()
                .cloned(),
        );
    }
    let named: BTreeSet<String> = resolved.keys().map(|key| key.name.clone()).collect();
    for (name, rels) in unresolved {
        if !named.contains(name) {
            let key = TypeKey {
                name: name.to_owned(),
                declared: None,
            };
            resolved.insert(key, rels);
        }
    }
    resolved
}

type Files = Vec<(String, u64)>;

/// The candidate production files a walk found, by crate directory, and every directory it could not list.
#[derive(Default)]
struct Inventory {
    crates: BTreeMap<String, Files>,
    missed: Vec<String>,
}

impl Inventory {
    /// The crates, or every directory the walk could not list: a partial inventory is the flattering one.
    fn complete(self) -> Result<BTreeMap<String, Files>, Unmeasured> {
        if self.missed.is_empty() {
            Ok(self.crates)
        } else {
            Err(Unmeasured {
                missed: self.missed,
            })
        }
    }
}

/// An entry that vanished between `read_dir` and its stat is no entry, not a directory that cannot be listed.
fn skip_vanished<T>(entry: std::io::Result<T>) -> std::io::Result<Option<T>> {
    match entry {
        Ok(value) => Ok(Some(value)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e),
    }
}

/// Every `.rs` file under `dir` that is not a test file, filed under `krate`. A subdirectory holding its own `Cargo.toml` is another crate, walked as one when `nested`, skipped otherwise. `target/` and `tests/` are not entered.
fn inventory(root: &Path, dir: &str, krate: &str, nested: bool, found: &mut Inventory) {
    let listed = fs::read_dir(root.join(dir)).and_then(|entries| {
        entries
            .filter_map(|entry| {
                skip_vanished((|| {
                    let entry = entry?;
                    Ok((
                        entry.file_name(),
                        entry.file_type()?,
                        entry.metadata()?.len(),
                    ))
                })())
                .transpose()
            })
            .collect::<std::io::Result<Vec<_>>>()
    });
    let mut entries = match listed {
        Ok(entries) => entries,
        Err(e) => {
            found
                .missed
                .push(format!("  {dir}/: directory could not be listed: {e}"));
            return;
        }
    };
    entries.sort_by(|a, b| a.0.cmp(&b.0));
    for (name, kind, len) in entries {
        let name = name.to_string_lossy();
        let path = format!("{dir}/{name}");
        if kind.is_dir() {
            if matches!(name.as_ref(), "target" | "tests") {
                continue;
            }
            if !root.join(&path).join("Cargo.toml").is_file() {
                inventory(root, &path, krate, nested, found);
            } else if nested {
                inventory(root, &path, &path, nested, found);
            }
        } else if name.ends_with(".rs") && !lex::is_test_file(&path) {
            found
                .crates
                .entry(krate.to_owned())
                .or_default()
                .push((path, len));
        }
    }
}

/// Every crate of the workspace: a directory under `crates/` or a nested one holding its own `Cargo.toml`.
fn inventory_all(root: &Path) -> Inventory {
    let mut found = Inventory::default();
    let top = SOURCE.trim_end_matches('/');
    match fs::read_dir(root.join(top)) {
        Ok(entries) => {
            let mut dirs = Vec::new();
            for entry in entries {
                match entry.and_then(|entry| Ok((entry.file_name(), entry.file_type()?))) {
                    Ok((name, kind)) if kind.is_dir() && name != "target" && name != "tests" => {
                        dirs.push(format!("{SOURCE}{}", name.to_string_lossy()));
                    }
                    Ok(_) => {}
                    Err(e) => found
                        .missed
                        .push(format!("  {SOURCE}: directory could not be listed: {e}")),
                }
            }
            dirs.sort();
            for dir in dirs {
                inventory(root, &dir, &dir, true, &mut found);
            }
        }
        Err(e) => found
            .missed
            .push(format!("  {SOURCE}: directory could not be listed: {e}")),
    }
    found
}

/// One crate's production lines and inherent impls, each file read once.
/// An error when a file could not be read or decoded, never a smaller tally.
fn tally(root: &Path, files: &[(String, u64)]) -> Result<Tally, Unmeasured> {
    let mut tally = Tally::default();
    let mut parts = BTreeMap::new();
    let mut missed = Vec::new();
    for (path, _) in files {
        let source = match fs::read(root.join(path)).map(String::from_utf8) {
            Ok(Ok(source)) => source,
            Ok(Err(_)) => {
                missed.push(format!("  {path}: does not decode as UTF-8"));
                continue;
            }
            Err(e) => {
                missed.push(format!("  {path}: could not be read: {e}"));
                continue;
            }
        };
        let production = lex::production(&source);
        tally.lines += lex::code_lines(&production);
        let file = Parts {
            declares: lex::declarations(&production),
            impls: lex::inherent_impls(&production),
        };
        parts.insert(path.clone(), file);
    }
    if !missed.is_empty() {
        return Err(Unmeasured { missed });
    }
    tally.impls = type_spreads(&parts);
    Ok(tally)
}

/// Every type of every crate over [`QUALIFYING_LINES`], widest first, then by crate, type name and declaring file.
fn spreads_of(crates: BTreeMap<String, Tally>) -> Vec<Spread> {
    let mut spreads: Vec<Spread> = crates
        .into_iter()
        .filter(|(_, tally)| tally.lines > QUALIFYING_LINES)
        .flat_map(|(krate, tally)| {
            tally.impls.into_iter().map(move |(key, files)| Spread {
                krate: krate.clone(),
                name: key.name,
                declared: key.declared,
                files: files.into_iter().collect(),
            })
        })
        .collect();
    spreads.sort_by(|a, b| {
        b.files
            .len()
            .cmp(&a.files.len())
            .then_with(|| a.krate.cmp(&b.krate))
            .then_with(|| a.name.cmp(&b.name))
            .then_with(|| a.declared.cmp(&b.declared))
    });
    spreads
}

/// Every type of every qualifying crate in the workspace, widest first.
fn spreads(root: &Path) -> Result<Vec<Spread>, Unmeasured> {
    let mut crates = BTreeMap::new();
    for (krate, files) in inventory_all(root).complete()? {
        crates.insert(krate, tally(root, &files)?);
    }
    Ok(spreads_of(crates))
}

/// The widest spread among qualifying crates; zero when no crate qualifies.
pub fn measured(root: &Path) -> Result<usize, Unmeasured> {
    Ok(widest(&spreads(root)?))
}

fn widest(spreads: &[Spread]) -> usize {
    spreads.first().map_or(0, |spread| spread.files.len())
}

/// A type over the ceiling. The path slot holds [`LABEL`], the baseline key a raise names, so a copy of the finding leads to a valid raise.
fn over(entry: &Entry, spread: &Spread) -> Option<Finding> {
    let found = POLICY.verdict(Some(entry), LABEL, spread.files.len())?;
    Some(Finding::new(
        format!(
            "{} — {} spans {}{}",
            found.line,
            spread.label(),
            spread.files.join(", "),
            spread
                .declared
                .as_ref()
                .map_or(String::new(), |file| format!("; declared in {file}")),
        ),
        found.remedy,
    ))
}

/// Every type over the ceiling that `keep` admits, or, when none is over, the ceiling against the widest spread (an entry or a tighten).
/// The single place the spread verdict is taken, for [`check`] and [`check_file`]. The ceiling is the widest spread's alone, so while any type is over, the ones under it say nothing.
fn spread_findings(
    recorded: &Baseline,
    spreads: &[Spread],
    keep: impl Fn(&Spread) -> bool,
) -> Vec<Finding> {
    let entry = recorded.entry(LABEL);
    let widest = widest(spreads);
    match entry {
        Some(entry) if widest > entry.ceiling => spreads
            .iter()
            .take_while(|spread| spread.files.len() > entry.ceiling)
            .filter(|spread| keep(spread))
            .filter_map(|spread| over(entry, spread))
            .collect(),
        _ => POLICY.verdict(entry, LABEL, widest).into_iter().collect(),
    }
}

fn unmeasured_finding(unmeasured: &Unmeasured) -> Finding {
    Finding::new(format!("  {unmeasured}"), UNMEASURED_REMEDY)
}

/// Every way the tree and the recorded ceiling disagree: each type over it,
/// a ceiling to tighten or to add, the budget, and any entry but [`LABEL`].
pub fn check(root: &Path) -> Vec<Finding> {
    let recorded = match POLICY.baseline(root) {
        Ok(recorded) => recorded,
        Err(problem) => return vec![POLICY.unparsed(&problem)],
    };
    let spreads = match spreads(root) {
        Ok(spreads) => spreads,
        Err(unmeasured) => return vec![unmeasured_finding(&unmeasured)],
    };
    let mut findings = spread_findings(&recorded, &spreads, |_| true);
    findings.extend(POLICY.budget_verdict(&recorded, 0));
    findings.extend(
        recorded
            .entries
            .iter()
            .filter(|entry| entry.path != LABEL)
            .map(|entry| POLICY.stale(&entry.path)),
    );
    findings
}

/// The spreads [`check`]'s verdict needs to be answered for crate `own`.
///
/// `own` is always tallied. When its widest spread already reaches the ceiling nothing else is read; otherwise the other crates are tallied largest first until one reaches the ceiling, or all have been.
fn spreads_for(root: &Path, own: &str, entry: Option<&Entry>) -> Result<Vec<Spread>, Unmeasured> {
    let reaches = |widest: usize| entry.is_some_and(|entry| widest >= entry.ceiling);
    let mut found = Inventory::default();
    // A crate deleted whole holds nothing, as the whole-tree walk finds it.
    if root.join(own).is_dir() {
        inventory(root, own, own, false, &mut found);
    }
    let files = found.complete()?.remove(own).unwrap_or_default();
    let own_tally = tally(root, &files)?;
    let settled = reaches(own_tally.widest());
    let mut crates = BTreeMap::from([(own.to_owned(), own_tally)]);
    if settled {
        return Ok(spreads_of(crates));
    }
    let mut others: Vec<(u64, String, Files)> = inventory_all(root)
        .complete()?
        .into_iter()
        .filter(|(krate, _)| krate != own)
        .map(|(krate, files)| (files.iter().map(|(_, len)| len).sum(), krate, files))
        .collect();
    others.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
    for (_, krate, files) in others {
        let other = tally(root, &files)?;
        let settled = reaches(other.widest());
        crates.insert(krate, other);
        if settled {
            break;
        }
    }
    Ok(spreads_of(crates))
}

/// The edit-time question: exactly [`check`]'s spread verdict, restricted to what an edit to `relative` can change.
/// A file that cannot widen or narrow a spread (a test file, one outside `crates/`) answers nothing; any other source file is answered, since its lines alone can carry its crate across [`QUALIFYING_LINES`]. An edit to the baseline re-runs the whole check.
pub fn check_file(root: &Path, relative: &str) -> Vec<Finding> {
    if POLICY.owns(relative) {
        return check(root);
    }
    if !size::tracked(relative) || lex::is_test_file(relative) {
        return Vec::new();
    }
    let Some(own) = crate_of(root, relative) else {
        return Vec::new();
    };
    let recorded = match POLICY.baseline(root) {
        Ok(recorded) => recorded,
        Err(problem) => return vec![POLICY.unparsed(&problem)],
    };
    match spreads_for(root, &own, recorded.entry(LABEL)) {
        Ok(spreads) => spread_findings(&recorded, &spreads, |spread| spread.krate == own),
        Err(unmeasured) => vec![unmeasured_finding(&unmeasured)],
    }
}

/// Lower the ceiling to the widest spread, and the budget with it, when the
/// spread fell. Refused when the tree could not be scanned whole.
pub fn tighten(root: &Path) -> Result<Vec<String>, GuardError> {
    let widest =
        measured(root).map_err(|unmeasured| GuardError::unmeasured("impl-spread", unmeasured))?;
    POLICY.tighten(root, &[(LABEL.to_owned(), widest)], 0)
}

#[cfg(test)]
#[path = "spread_tests.rs"]
mod tests;
