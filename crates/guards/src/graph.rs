//! What the crate manifests are required to say, checked against them.
//!
//! Three rules live here.
//!
//! The dependency direction `CLAUDE.md` states: every edge points to a lower
//! rank in [`RANK`].
//!
//! Where a third-party version may be written: in `[workspace.dependencies]`
//! in the root manifest, inherited from there.
//!
//! A crate exactly one other crate links is signed for: it fails unless
//! [`EXEMPTIONS_FILE`] carries a `<crate> <reason>` line, and an exemption for
//! a crate that no longer has exactly one consumer is itself a finding. A
//! consumer is a shipped dependency ([`consumers`]), so a test line cannot buy
//! the exemption. A shell-layer crate ([`SHELL_LAYER`]) signs one line saying
//! its second consumer is the next shell.
//!
//! Every violation names the sentence it enforces: `CLAUDE.md`'s
//! *Architecture* section, [`APP_DEPENDENCY_CEILING`], or the root
//! `Cargo.toml`.

use std::cmp::Ordering;
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};

use crate::Finding;
use crate::exemption;

/// Every crate's rank. A crate may depend by path, in any dependency table, only
/// on a crate of a strictly lower rank, so no cycle can form. Rank 0 links no
/// sibling at all. This table is the single source of the graph.
pub const RANK: &[(&str, u8)] = &[
    ("ui-egui", 8),
    ("gateway", 7),
    ("ui-model", 7),
    ("control-handlers", 6),
    ("control-wire", 5),
    ("backtest", 5),
    ("session", 5),
    ("drawings", 4),
    ("stores", 4),
    ("chart", 3),
    ("feed", 3),
    ("paper", 3),
    ("strategy", 3),
    ("alerts", 2),
    ("broker-mt5", 2),
    ("chart-interaction", 2),
    ("feed-binance", 2),
    ("feed-hyperliquid", 2),
    ("feed-plugin", 2),
    // The second shell over the core: it links session and control-handlers, so it sits above them.
    ("cli", 7),
    ("mcp", 2),
    ("pine", 2),
    ("sim", 2),
    ("control-host", 1),
    ("control-local", 1),
    ("feed-mt5", 1),
    ("indicators", 1),
    ("orderflow", 1),
    ("replay", 1),
    ("sources", 1),
    ("trading", 1),
    ("workspace", 1),
    ("appearance", 0),
    ("backpressure", 0),
    ("control", 0),
    ("engine", 0),
    ("guards", 0),
    ("layers", 0),
    ("operability", 0),
    ("orderbook", 0),
    ("platform", 0),
    ("test-support", 0),
];

/// The crates a manifest may name only in a `[dev-dependencies]` table, never
/// in a plain, target or build one: test code no shipped binary may carry.
const DEV_ONLY: &[&str] = &["test-support"];

/// The crate whose shipped sibling dependencies are capped.
const TOP_OF_THE_GRAPH: &str = "ui-egui";

/// How many sibling crates `ui-egui` may ship with: non-optional path entries of
/// its plain and target tables. Shrink-only: going over is a finding, and so is
/// sitting under it.
///
/// Counted over the whole [`SHELL_LAYER`], less the layer's own crates, so
/// moving wiring into a shell-layer crate changes no number.
pub const APP_DEPENDENCY_CEILING: usize = 25;

/// The shell layer: the crates that may link what owns threads, sockets and OS
/// windows, counted as one by [`APP_DEPENDENCY_CEILING`].
pub const SHELL_LAYER: &[&str] = &["ui-egui"];

/// What a `feed-*` venue crate may reach, and nothing else. No feed may depend
/// on another feed.
const FEEDS_MAY_REACH: &[&str] = &["engine", "orderbook", "sources"];

/// The crates only the named crates may link, in any dependency table. A name
/// ending in `*` covers every crate it prefixes.
const CONSUMED_ONLY_BY: &[(&str, &[&str])] = &[
    ("ui-egui", &[]),
    ("backtest", &[]),
    ("guards", &[]),
    ("cli", &[]),
    ("mcp", &[]),
    ("platform", SHELL_LAYER),
    ("feed", SHELL_LAYER),
    ("gateway", SHELL_LAYER),
    ("broker-mt5", &["ui-egui", "feed"]),
    ("feed-*", &["ui-egui", "feed"]),
];

fn rank_of(krate: &str) -> Option<u8> {
    RANK.iter()
        .find(|(name, _)| *name == krate)
        .map(|(_, rank)| *rank)
}

/// The only crates that may link `krate`, if [`CONSUMED_ONLY_BY`] restricts it.
fn allowed_consumers(krate: &str) -> Option<&'static [&'static str]> {
    CONSUMED_ONLY_BY
        .iter()
        .find(|(name, _)| match name.strip_suffix('*') {
            Some(prefix) => krate.starts_with(prefix),
            None => *name == krate,
        })
        .map(|(_, consumers)| *consumers)
}

/// The rule a dependency-direction finding cites.
const RULE_DIRECTION: &str = "CLAUDE.md: Architecture, dependency direction";

/// The rule a coverage finding cites.
const RULE_CRATE_LIST: &str = "CLAUDE.md: Architecture, the crate list";

/// The rule a dev-only finding cites.
const RULE_DEV_ONLY: &str =
    "CLAUDE.md: Architecture, leaves stay leaves and `test-support` is dev-only";

/// The rule a restricted-consumer finding cites.
const RULE_CONSUMERS: &str = "CLAUDE.md: Architecture, leaves stay leaves and the `feed`, `gateway` and `platform` exceptions";

/// Where the cap on `ui-egui` is written: the constant is the rule.
const RULE_APP_CEILING: &str = "crates/guards/src/graph.rs: APP_DEPENDENCY_CEILING";

/// Where a third-party version may be stated: the root manifest's own table.
const RULE_WORKSPACE_DEPENDENCIES: &str = "Cargo.toml: [workspace.dependencies]";

/// Where a crate's lint strictness comes from.
const RULE_WORKSPACE_LINTS: &str = "Cargo.toml: [workspace.lints]";

/// What the guard asks for when an edge points the wrong way.
pub const REMEDY_DIRECTION: &str = "A crate manifest declares an edge to a crate whose rank is not below its own. Remove it and \
     reach the capability the other way — through a port the lower crate defines and the higher \
     one implements. If the edge is genuinely correct, the graph changed: re-rank the crates in \
     `RANK` in `crates/guards/src/graph.rs` so every edge points down, which is where that \
     argument is signed.";

/// What the guard asks for when a feed reaches past what a feed may link.
pub const REMEDY_FEEDS: &str = "A `feed-*` venue may link only `engine`, `orderbook` and `sources`, and never another \
     venue. Remove the edge: what the venue needed belongs in the feed host (`feed`), which \
     runs the venues and links what they report into.";

/// What the guard asks for when a crate links one it is not allowed to.
pub const REMEDY_CONSUMERS: &str = "The crate this manifest links is one only named crates may link: a leaf nothing links, \
     `platform` for the window alone, the feed host and its venues, the one place below \
     the shell layer with runtimes, threads and network, or `gateway`, the control listener \
     the shell layer opens; `SHELL_LAYER` names its crates. Remove the edge and reach the capability through \
     a port the lower crate defines. `CONSUMED_ONLY_BY` in `crates/guards/src/graph.rs` is the \
     list.";

/// What the guard asks for when test code would ship.
pub const REMEDY_DEV_ONLY: &str = "A dev-only crate holds test code a shipped binary must never carry, so a manifest may \
     name it only under `[dev-dependencies]` (or a target's dev table). Move the entry there; \
     if production code needs what it holds, that code belongs in a crate that ships. \
     `DEV_ONLY` in `crates/guards/src/graph.rs` is the list.";

/// What the guard asks for when a crate has no rank at all.
pub const REMEDY_COVERAGE: &str = "A crate is not covered by the dependency table, so the one-way direction is unenforced for \
     it — which looks green and is worse than a failure. Give it a rank in `RANK` in \
     `crates/guards/src/graph.rs`, above everything it depends on and below everything that \
     depends on it, and name it in `CLAUDE.md`'s architecture section.";

/// What the guard asks for when `ui-egui` ships with more siblings than its cap.
pub const REMEDY_CEILING_OVER: &str = "`ui-egui` ships with more sibling crates than `APP_DEPENDENCY_CEILING` in \
     `crates/guards/src/graph.rs` allows. Move a crate only tests use to `[dev-dependencies]`, \
     make one only a harness uses optional behind its feature, or move the code that needs it \
     into a crate below the shell layer. The count is the whole `SHELL_LAYER`'s links outside \
     itself, so moving code between shell-layer crates never pays for a link. The ceiling only \
     shrinks.";

/// What the guard asks for when `ui-egui` ships with fewer siblings than its cap.
pub const REMEDY_CEILING_UNDER: &str = "`ui-egui` ships with fewer sibling crates than `APP_DEPENDENCY_CEILING` in \
     `crates/guards/src/graph.rs`. Lower the constant to the measured number, so the crate \
     that left cannot come back unnoticed.";

/// What the guard asks for when a manifest pins its own third-party source.
pub const REMEDY_VERSIONS: &str = "A third-party source is stated outside the root manifest. Move the version into \
     `[workspace.dependencies]` in the root `Cargo.toml` and inherit it here with \
     `{ workspace = true }`. A version stated in two places is a version that can disagree with \
     itself, and the second place is the one nobody updates.";

/// What the guard asks for when a crate does not inherit the workspace lints.
pub const REMEDY_LINTS: &str = "A crate does not inherit `[workspace.lints]`. Add `[lints]` with `workspace = true` to it. \
     Without that, the crate is checked at a different strictness from the rest of the \
     workspace, so `cargo clippy -p <crate>` can pass on code CI rejects — the whole failure the \
     lints table was introduced to end.";

/// The signed single-consumer exemptions: `<crate> <reason>` per line.
pub const EXEMPTIONS_FILE: &str = "crates/guards/single-consumer-exemptions.txt";

/// What the guard asks for when a crate has one consumer and no exemption.
pub const REMEDY_SINGLE_CONSUMER: &str = "A crate linked by exactly one other workspace crate is \
    that crate with a manifest: it moved lines without drawing a boundary anything else can \
    reuse. Give it a second shipped consumer (backtest, the bot, another domain crate), fold it \
    back into its consumer, or sign for it with one `<crate> <reason>` line in \
    crates/guards/single-consumer-exemptions.txt saying why one consumer is the design. A \
    shell-layer crate (`SHELL_LAYER` in crates/guards/src/graph.rs) that only `ui-egui` links is \
    that design, not a fold-back case: its second consumer is the next shell, so sign for it \
    with that reason.";

/// What the guard asks for when an exemption line is malformed or stale.
pub const REMEDY_EXEMPTION: &str = "Every line in crates/guards/single-consumer-exemptions.txt is \
    blank, a `#` comment, or `<crate> <reason>`: a directory under crates/ with exactly one \
    shipped consumer, and why. An exemption for a crate that is gone, or no longer has exactly \
    one consumer, permits nothing — delete the line.";

/// Every violation of the crate graph and of manifest hygiene, and every
/// unsigned single-consumer crate.
pub fn check(root: &Path) -> Vec<Finding> {
    let mut findings = check_against(root, APP_DEPENDENCY_CEILING);
    findings.extend(unsigned_consumers(root));
    findings
}

fn check_against(root: &Path, app_ceiling: usize) -> Vec<Finding> {
    let manifests = crate_manifests(root);
    let mut findings = Vec::new();
    findings.extend(feeds_reach_the_domain_only(&manifests));
    findings.extend(restricted_crates_keep_their_consumers(&manifests));
    findings.extend(dev_only_crates_stay_in_dev_tables(&manifests));
    findings.extend(nothing_depends_upwards(&manifests));
    findings.extend(every_crate_is_ranked(&manifests));
    findings.extend(the_top_stays_under_its_ceiling(&manifests, app_ceiling));
    findings.extend(the_architecture_list_names_every_crate(root, &manifests));
    findings.extend(versions_live_in_the_root_manifest(&manifests));
    findings.extend(every_crate_inherits_the_lints(&manifests));
    findings
}

/// The same checks narrowed to one file, for the edit-time hook; the whole-repo
/// checks run either way.
pub fn check_file(root: &Path, relative: &str) -> Vec<Finding> {
    if !in_scope(relative) {
        return Vec::new();
    }
    check(root)
}

/// Whether a workspace-relative path is one this guard reads. The root
/// `Cargo.toml` is included, since editing it is how a version finding is fixed.
fn in_scope(relative: &str) -> bool {
    relative == "CLAUDE.md"
        || relative == "Cargo.toml"
        || relative == EXEMPTIONS_FILE
        || (relative.starts_with("crates/") && relative.ends_with("/Cargo.toml"))
}

/// One crate's manifest: the directory name and the text.
pub(crate) struct Manifest {
    /// The directory under `crates/`, which is how every rule names a crate.
    pub(crate) name: String,
    /// The manifest as written.
    text: String,
}

/// Every crate manifest under `crates/`, sorted by name. An unlistable
/// directory or unreadable manifest is simply absent.
pub(crate) fn crate_manifests(root: &Path) -> Vec<Manifest> {
    let mut manifests = Vec::new();
    let Ok(entries) = fs::read_dir(root.join("crates")) else {
        return manifests;
    };
    for entry in entries.flatten() {
        let dir: PathBuf = entry.path();
        let Ok(text) = fs::read_to_string(dir.join("Cargo.toml")) else {
            continue;
        };
        let name = dir
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        manifests.push(Manifest { name, text });
    }
    manifests.sort_by(|a, b| a.name.cmp(&b.name));
    manifests
}

/// The sibling crates a manifest depends on by path, sorted and deduplicated.
/// Read through [`dependency_entries`], not a literal `path = "../` scan, which
/// would miss `path="../pine"`.
fn path_dependencies(text: &str) -> Vec<String> {
    let mut siblings: Vec<String> = dependency_entries(text)
        .iter()
        .filter_map(|(_, value)| path_target(value))
        .collect();
    siblings.sort();
    siblings.dedup();
    siblings
}

/// The sibling crates a manifest ships with: non-optional path entries of its
/// plain and target tables, each once.
fn shipped_path_dependencies(text: &str) -> Vec<String> {
    let mut siblings: Vec<String> = dependency_entries_in(text, is_production_section)
        .iter()
        .filter(|(_, value)| !is_optional(value))
        .filter_map(|(_, value)| path_target(value))
        .collect();
    siblings.sort();
    siblings.dedup();
    siblings
}

/// The sibling crates the crates of `layer` ship with, each once, less the
/// layer's own crates: what [`APP_DEPENDENCY_CEILING`] counts.
fn links_outside_the_layer(manifests: &[Manifest], layer: &[&str]) -> BTreeSet<String> {
    manifests
        .iter()
        .filter(|manifest| layer.contains(&manifest.name.as_str()))
        .flat_map(|manifest| shipped_path_dependencies(&manifest.text))
        .filter(|dependency| !layer.contains(&dependency.as_str()))
        .collect()
}

/// Whether a dependency's value marks it `optional = true`, spaced or not.
fn is_optional(value: &str) -> bool {
    value.split("optional").skip(1).any(|after_key| {
        after_key
            .trim_start()
            .strip_prefix('=')
            .is_some_and(|after_equals| after_equals.trim_start().starts_with("true"))
    })
}

/// The sibling crate a dependency's value points at, if it points at one.
/// Whitespace-tolerant on both sides of the `=`.
fn path_target(value: &str) -> Option<String> {
    let after_key = value.split_once("path")?.1;
    let after_equals = after_key.trim_start().strip_prefix('=')?;
    let inside = after_equals.trim_start().strip_prefix('"')?;
    let sibling = inside.strip_prefix("../")?;
    Some(sibling.split('"').next()?.to_owned())
}

fn feeds_reach_the_domain_only(manifests: &[Manifest]) -> Vec<Finding> {
    let mut findings = Vec::new();
    for manifest in manifests {
        if !manifest.name.starts_with("feed-") {
            continue;
        }
        for dependency in path_dependencies(&manifest.text) {
            if FEEDS_MAY_REACH.contains(&dependency.as_str()) {
                continue;
            }
            findings.push(Finding::new(
                format!(
                    "crates/{}/Cargo.toml: depends on `{dependency}`: a feed produces trades and \
                     has no business linking anything else — and no feed may depend on another \
                     feed — {RULE_DIRECTION}",
                    manifest.name
                ),
                REMEDY_FEEDS,
            ));
        }
    }
    findings
}

fn restricted_crates_keep_their_consumers(manifests: &[Manifest]) -> Vec<Finding> {
    let mut findings = Vec::new();
    for manifest in manifests {
        for dependency in path_dependencies(&manifest.text) {
            let Some(consumers) = allowed_consumers(&dependency) else {
                continue;
            };
            if consumers.contains(&manifest.name.as_str()) {
                continue;
            }
            let who = if consumers.is_empty() {
                "no crate".to_owned()
            } else {
                format!("only `{}`", consumers.join("`, `"))
            };
            findings.push(Finding::new(
                format!(
                    "crates/{}/Cargo.toml: depends on `{dependency}`, which {who} may link — \
                     {RULE_CONSUMERS}",
                    manifest.name
                ),
                REMEDY_CONSUMERS,
            ));
        }
    }
    findings
}

fn dev_only_crates_stay_in_dev_tables(manifests: &[Manifest]) -> Vec<Finding> {
    let mut findings = Vec::new();
    for manifest in manifests {
        let mut shipped: Vec<String> = dependency_entries_in(&manifest.text, is_non_dev_section)
            .iter()
            .filter_map(|(_, value)| path_target(value))
            .filter(|dependency| DEV_ONLY.contains(&dependency.as_str()))
            .collect();
        shipped.dedup();
        for dependency in shipped {
            findings.push(Finding::new(
                format!(
                    "crates/{}/Cargo.toml: names `{dependency}` outside `[dev-dependencies]`, \
                     so its test code would build into the crate — {RULE_DEV_ONLY}",
                    manifest.name
                ),
                REMEDY_DEV_ONLY,
            ));
        }
    }
    findings
}

fn nothing_depends_upwards(manifests: &[Manifest]) -> Vec<Finding> {
    let mut findings = Vec::new();
    for manifest in manifests {
        // An unranked crate is `every_crate_is_ranked`'s finding.
        let Some(own) = rank_of(&manifest.name) else {
            continue;
        };
        for dependency in path_dependencies(&manifest.text) {
            let Some(theirs) = rank_of(&dependency) else {
                // A crate without a rank is reported once, as that crate.
                if !manifests.iter().any(|m| m.name == dependency) {
                    findings.push(Finding::new(
                        format!(
                            "crates/{}/Cargo.toml: depends by path on `{dependency}`, which is no \
                             ranked crate under `crates/` — {RULE_DIRECTION}",
                            manifest.name
                        ),
                        REMEDY_COVERAGE,
                    ));
                }
                continue;
            };
            if theirs < own {
                continue;
            }
            findings.push(Finding::new(
                format!(
                    "crates/{}/Cargo.toml: depends on `{dependency}` (rank {theirs}), which is not \
                     below its own rank {own}, so the edge reverses the one-way direction — \
                     {RULE_DIRECTION}",
                    manifest.name
                ),
                REMEDY_DIRECTION,
            ));
        }
    }
    findings
}

fn every_crate_is_ranked(manifests: &[Manifest]) -> Vec<Finding> {
    manifests
        .iter()
        .filter(|manifest| rank_of(&manifest.name).is_none())
        .map(|manifest| {
            Finding::new(
                format!(
                    "crates/{}/Cargo.toml: no rank covers this crate, so the one-way direction is \
                     unenforced for it — {RULE_DIRECTION}",
                    manifest.name
                ),
                REMEDY_COVERAGE,
            )
        })
        .collect()
}

fn the_top_stays_under_its_ceiling(manifests: &[Manifest], ceiling: usize) -> Vec<Finding> {
    if !manifests.iter().any(|m| m.name == TOP_OF_THE_GRAPH) {
        return Vec::new();
    }
    let shipped = links_outside_the_layer(manifests, SHELL_LAYER).len();
    let (remedy, line) = match shipped.cmp(&ceiling) {
        Ordering::Equal => return Vec::new(),
        Ordering::Greater => (
            REMEDY_CEILING_OVER,
            format!(
                "crates/{TOP_OF_THE_GRAPH}/Cargo.toml: ships with {shipped} sibling crates, over the \
             ceiling of {ceiling} — {RULE_APP_CEILING}"
            ),
        ),
        Ordering::Less => (
            REMEDY_CEILING_UNDER,
            format!(
                "crates/{TOP_OF_THE_GRAPH}/Cargo.toml: ships with {shipped} sibling crates, under the \
             ceiling of {ceiling}: lower `APP_DEPENDENCY_CEILING` to {shipped} — \
             {RULE_APP_CEILING}"
            ),
        ),
    };
    vec![Finding::new(line, remedy)]
}

fn the_architecture_list_names_every_crate(root: &Path, manifests: &[Manifest]) -> Vec<Finding> {
    let Ok(doc) = fs::read_to_string(root.join("CLAUDE.md")) else {
        return vec![Finding::new(
            format!(
                "CLAUDE.md: could not be read, so no crate could be checked against its \
                     architecture list — {RULE_CRATE_LIST}"
            ),
            REMEDY_COVERAGE,
        )];
    };
    let names: Vec<&str> = doc.split('`').skip(1).step_by(2).collect();
    manifests
        .iter()
        .filter(|manifest| !names.iter().any(|name| covers(name, &manifest.name)))
        .map(|manifest| {
            Finding::new(
                format!(
                    "CLAUDE.md: the architecture list does not name `{}` — {RULE_CRATE_LIST}",
                    manifest.name
                ),
                REMEDY_COVERAGE,
            )
        })
        .collect()
}

/// Whether a name `CLAUDE.md` writes in backticks covers `krate`: its own name,
/// or a family glob such as `control-*`. A glob's prefix ends in `-`, so no
/// stray `*` can cover the whole workspace.
pub(crate) fn covers(name: &str, krate: &str) -> bool {
    name == krate
        || name
            .strip_suffix('*')
            .is_some_and(|prefix| prefix.ends_with('-') && krate.starts_with(prefix))
}

/// The keys by which a dependency pins its own source rather than inheriting
/// one: `version`, and those that escape the registry (a git revision).
const SOURCE_PINNING_KEYS: &[&str] = &["version", "git", "tag", "rev", "branch", "path"];

fn versions_live_in_the_root_manifest(manifests: &[Manifest]) -> Vec<Finding> {
    let mut findings = Vec::new();
    for manifest in manifests {
        for (name, value) in dependency_entries(&manifest.text) {
            // `quantick-*` crates depend by path and state no version.
            if name.starts_with("quantick-") {
                continue;
            }
            // A bare `foo = "1"` or an inline table with a pinning key states outside the root what only the root may state.
            let pins_its_own_source = value.starts_with('"')
                || SOURCE_PINNING_KEYS.iter().any(|key| {
                    value.contains(&format!("{key} =")) || value.contains(&format!("{key}="))
                });
            if !pins_its_own_source {
                continue;
            }
            findings.push(Finding::new(
                format!(
                    "crates/{}/Cargo.toml: `{name} = {value}` states a third-party source outside \
                     the root manifest — {RULE_WORKSPACE_DEPENDENCIES}",
                    manifest.name
                ),
                REMEDY_VERSIONS,
            ));
        }
    }
    findings
}

fn every_crate_inherits_the_lints(manifests: &[Manifest]) -> Vec<Finding> {
    manifests
        .iter()
        .filter(|manifest| {
            !manifest
                .text
                .split("[lints]")
                .skip(1)
                .any(|rest| rest.lines().any(|line| line.trim() == "workspace = true"))
        })
        .map(|manifest| {
            Finding::new(
                format!(
                    "crates/{}/Cargo.toml: does not inherit the workspace lints — \
                     {RULE_WORKSPACE_LINTS}",
                    manifest.name
                ),
                REMEDY_LINTS,
            )
        })
        .collect()
}

/// Whether a section header opens a table of dependencies — plain, dev, build,
/// or any of the `[target.'cfg(…)'.…]` variants.
fn is_dependency_section(header: &str) -> bool {
    header.ends_with("dependencies]")
}

/// Whether a section header opens a table of dependencies the crate *ships*
/// with: plain or target-specific, never dev or build.
fn is_production_section(header: &str) -> bool {
    is_dependency_section(header)
        && !header.ends_with("dev-dependencies]")
        && !header.ends_with("build-dependencies]")
}

/// Whether a section header opens a dependency table that is not a dev one:
/// plain, build or target-specific. What a [`DEV_ONLY`] crate may not appear in.
fn is_non_dev_section(header: &str) -> bool {
    is_dependency_section(header) && !header.ends_with("dev-dependencies]")
}

/// Whether every bracket a value opened has been closed. Counting characters
/// ignores quoted brackets, which no dependency value here has.
fn brackets_balance(value: &str) -> bool {
    let opened = value.chars().filter(|c| *c == '{' || *c == '[').count();
    let closed = value.chars().filter(|c| *c == '}' || *c == ']').count();
    opened == closed
}

/// Every dependency entry in a manifest, as `(name, value)`, with a multi-line
/// value joined into one. Splits on the first `=` wherever it falls.
fn dependency_entries(text: &str) -> Vec<(String, String)> {
    dependency_entries_in(text, is_dependency_section)
}

/// [`dependency_entries`], over only the sections `section` accepts.
fn dependency_entries_in(text: &str, section: fn(&str) -> bool) -> Vec<(String, String)> {
    let mut entries = Vec::new();
    let mut in_dependencies = false;
    let mut unclosed: Option<(String, String)> = None;

    for line in text.lines() {
        let trimmed = line.trim();

        // A value awaiting its closing bracket swallows this line, comments included.
        if let Some((name, value)) = unclosed.take() {
            let value = format!("{value} {trimmed}");
            if brackets_balance(&value) {
                entries.push((name, value));
            } else {
                unclosed = Some((name, value));
            }
            continue;
        }

        if trimmed.starts_with('[') {
            in_dependencies = section(trimmed);
            continue;
        }
        if !in_dependencies || trimmed.starts_with('#') || trimmed.is_empty() {
            continue;
        }
        let Some((name, value)) = trimmed.split_once('=') else {
            continue;
        };
        let entry = (name.trim().to_owned(), value.trim().to_owned());
        if brackets_balance(&entry.1) {
            entries.push(entry);
        } else {
            unclosed = Some(entry);
        }
    }
    // An entry that never closed is malformed; report what was read.
    entries.extend(unclosed);
    entries
}

/// Every crate under `crates/` with the other crates whose shipped dependencies
/// name it by path, sorted both ways. Dev and build dependencies are not consumers.
pub fn consumers(root: &Path) -> Vec<(String, Vec<String>)> {
    let manifests = crate_manifests(root);
    manifests
        .iter()
        .map(|target| {
            let by: Vec<String> = manifests
                .iter()
                .filter(|consumer| consumer.name != target.name)
                .filter(|consumer| {
                    dependency_entries_in(&consumer.text, is_production_section)
                        .iter()
                        .filter_map(|(_, value)| path_target(value))
                        .any(|sibling| sibling == target.name)
                })
                .map(|consumer| consumer.name.clone())
                .collect();
            (target.name.clone(), by)
        })
        .collect()
}

/// Every crate with exactly one shipped consumer, with that consumer, sorted.
pub fn single_consumers(root: &Path) -> Vec<(String, String)> {
    consumers(root)
        .into_iter()
        .filter_map(|(krate, by)| match by.as_slice() {
            [only] => Some((krate, only.clone())),
            _ => None,
        })
        .collect()
}

/// Every single-consumer crate without an exemption, and every exemption that
/// is malformed or permits nothing. A malformed line is no exemption.
fn unsigned_consumers(root: &Path) -> Vec<Finding> {
    let read = exemption::read(root, EXEMPTIONS_FILE, None, REMEDY_EXEMPTION, &|_| None);
    let (exempt, mut findings) = match read {
        Ok(read) => read,
        Err(problem) => return vec![Finding::new(problem.to_string(), REMEDY_EXEMPTION)],
    };
    let consumers = consumers(root);
    for (krate, by) in &consumers {
        if let [only] = by.as_slice()
            && !exempt.iter().any(|e| &e.key == krate)
        {
            findings.push(Finding::new(
                format!("  crates/{krate}: its only consumer is `{only}`, and it is not exempt"),
                REMEDY_SINGLE_CONSUMER,
            ));
        }
    }
    for exemption in &exempt {
        let stale = match consumers.iter().find(|(krate, _)| krate == &exemption.key) {
            None => Some("is not a crate under crates/".to_owned()),
            Some((_, by)) if by.len() != 1 => Some(format!("has {} consumers", by.len())),
            Some(_) => None,
        };
        if let Some(stale) = stale {
            findings.push(Finding::new(
                format!(
                    "  {EXEMPTIONS_FILE}:{}: {} {stale} — delete the line",
                    exemption.line, exemption.key
                ),
                REMEDY_EXEMPTION,
            ));
        }
    }
    findings
}

/// Every path edge the manifests declare, in any table, each once.
pub fn edges(root: &Path) -> usize {
    crate_manifests(root)
        .iter()
        .map(|manifest| path_dependencies(&manifest.text).len())
        .sum()
}

/// The longest chain of path edges the manifests declare: the depth [`RANK`]
/// has to fit. A cycle is cut where the walk meets it again.
pub fn max_depth(root: &Path) -> usize {
    let graph: BTreeMap<String, Vec<String>> = crate_manifests(root)
        .into_iter()
        .map(|manifest| {
            let below = path_dependencies(&manifest.text);
            (manifest.name, below)
        })
        .collect();
    let mut depths = BTreeMap::new();
    graph
        .keys()
        .map(|krate| depth_below(krate, &graph, &mut depths, &mut BTreeSet::new()))
        .max()
        .unwrap_or(0)
}

/// The longest chain below `krate`, memoised in `depths`; `walking` ends a cycle.
fn depth_below(
    krate: &str,
    graph: &BTreeMap<String, Vec<String>>,
    depths: &mut BTreeMap<String, usize>,
    walking: &mut BTreeSet<String>,
) -> usize {
    if let Some(depth) = depths.get(krate) {
        return *depth;
    }
    if !walking.insert(krate.to_owned()) {
        return 0;
    }
    let depth = graph
        .get(krate)
        .into_iter()
        .flatten()
        .map(|below| 1 + depth_below(below, graph, depths, walking))
        .max()
        .unwrap_or(0);
    walking.remove(krate);
    depths.insert(krate.to_owned(), depth);
    depth
}

#[cfg(test)]
#[path = "graph_tests.rs"]
mod graph_tests;
