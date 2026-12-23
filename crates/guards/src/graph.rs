//! What the crate manifests are required to say, checked against them.
//!
//! Four rules live here, and all guard against drift nobody notices.
//!
//! The dependency direction `CLAUDE.md` states. That line is the contract a
//! reviewer cites to call a reverse edge a blocker, so the guard fails when
//! the line stops matching the workspace.
//!
//! And where a third-party version may be written down — in
//! `[workspace.dependencies]` in the root manifest, inherited from there, so
//! that a version and its feature set are stated once and a reader opens one
//! place to learn them.
//!
//! And a crate exactly one other crate links is signed for: a crate whose
//! one consumer is `ui-egui` is `ui-egui` with a manifest, and backtest and
//! the bot stay as far from it as before. It fails unless [`EXEMPTIONS_FILE`]
//! carries a `<crate> <reason>` line, and an exemption for a crate that no
//! longer has exactly one consumer is itself a finding. A consumer is a
//! shipped dependency ([`consumers`]), so a test line cannot buy the
//! exemption. A shell-layer crate ([`SHELL_LAYER`]) signs one line saying its
//! second consumer is the next shell.
//!
//! And only the crates [`PINE_CONSUMERS`] names link `pine`, a list that only
//! shrinks: Pine runs imported indicators, and nothing new is built on it.
//!
//! # Why this is a guard and not an integration test
//!
//! It reads manifests and compares strings. An integration test in a crate's
//! `tests/` directory makes cargo build that crate and its whole dependency
//! tree first, so "did I just add a reverse edge?" would be asked only by a
//! session building that crate. Here it costs what every other guard costs,
//! which is the whole argument of [`crate`]'s own doc comment: a check nobody
//! can afford to ask is a check that runs late, and late is exactly when its
//! finding costs the most.
//!
//! # Where each finding's rule is written
//!
//! Every violation names the sentence it enforces, so the agent that trips one
//! reads that sentence rather than the whole of `CLAUDE.md`. Seven of the
//! twelve checks cite `CLAUDE.md`'s *Architecture* section. The rest cite where
//! their rule is honestly written: the cap on `ui-egui` is
//! [`APP_DEPENDENCY_CEILING`], the test-only features are ADR 0001's fence,
//! the crates that may link `pine` ([`PINE_CONSUMERS`]) are ADR 0005's,
//! and the two manifest-hygiene checks cite the root `Cargo.toml`, whose
//! `[workspace.dependencies]` and `[workspace.lints]` are the statement, and
//! no prose restates them.
//!
//! Every check reads dependencies through [`crate::manifest`], one parser
//! for every shape cargo accepts, so no check can see an edge another misses.

use std::cmp::Ordering;
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::Path;

use crate::Finding;
use crate::exemption;
use crate::manifest::{self, Dependency};
use crate::walk::{self, Missed};

/// Every crate's rank. A crate may depend by path, in any dependency table
/// (dev, build and target ones included), only on a crate of a strictly lower
/// rank, so no edge can point up or sideways and no cycle can form.
///
/// Each rank is the longest chain of edges below the crate today, so the top
/// rank is the graph's depth. Rank 0 links no sibling at all: `guards` has to
/// answer before anything is built, and `platform` keeps domain types and the
/// UI toolkit out of the OS-window calls.
///
/// This table is the single source of the graph. `AGENTS.md`'s map lists crates
/// and what they own and points here for ranks; this is the copy a review
/// cites, because it is the copy that can fail.
pub const RANK: &[(&str, u8)] = &[
    ("ui-egui", 9),
    ("shell-runtime", 8),
    ("gateway", 7),
    ("ui-model", 7),
    ("control-handlers", 6),
    ("control-wire", 5),
    ("backtest", 5),
    ("session", 5),
    ("drawings", 4),
    ("script-js", 4),
    ("stores", 4),
    ("chart", 3),
    ("feed", 3),
    ("paper", 3),
    ("strategy", 3),
    ("alerts", 2),
    ("broker-mt5", 2),
    ("broker-plugin", 2),
    ("chart-interaction", 2),
    ("feed-binance", 2),
    ("feed-hyperliquid", 2),
    ("feed-plugin", 2),
    // The second shell over the core: it links session and control-handlers, so it sits above them.
    ("cli", 7),
    ("mcp", 2),
    ("orderflow", 2),
    ("pine", 2),
    ("script-lint", 2),
    ("sim", 2),
    ("control-host", 1),
    ("control-local", 1),
    ("feed-mt5", 1),
    ("indicators", 1),
    ("orderflow-core", 1),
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
    ("plugin-protocol", 0),
    ("test-support", 0),
];

/// The crates a manifest may name only in a `[dev-dependencies]` table, never
/// in a plain, target or build one: test code no shipped binary may carry.
const DEV_ONLY: &[&str] = &["test-support"];

/// The features of a crate that only a test build may turn on, by crate.
///
/// A workspace build unifies features, so a test-only feature named from a
/// plain, target or build table — or from any crate's `[features]` table —
/// would compile test seams into the shipped binary. A manifest names these
/// from a `[dev-dependencies]` table alone. ADR 0001's safety fences ask it of
/// `shell-runtime`, whose `test-support` carries the recording alert sink and
/// the wall-clock pin, and of `session`, whose `test-support` carries the test
/// tab shell.
const DEV_ONLY_FEATURES: &[(&str, &[&str])] = &[
    ("shell-runtime", &["test-support"]),
    ("session", &["test-support"]),
];

/// The crate whose shipped sibling dependencies are capped.
const TOP_OF_THE_GRAPH: &str = "ui-egui";

/// How many sibling crates `ui-egui` may ship with: non-optional path entries of
/// its plain and target tables, never dev or build ones.
///
/// Shrink-only, like the size ratchet: going over is a finding, and so is
/// sitting under it, which asks for the lower number. A crate only a test
/// needs goes to `[dev-dependencies]`; one only a harness needs is optional.
///
/// What is counted is the whole [`SHELL_LAYER`]'s reach outside itself: every
/// sibling any shell-layer crate ships with, once, less the layer's own
/// crates. So moving wiring from `ui-egui` into a shell-layer crate moves its
/// links with it and changes no number: the `ui-egui` → shell-layer edge is not
/// counted, and a sibling both still link counts once. While the layer is
/// `ui-egui` alone, that is exactly `ui-egui`'s own count.
pub const APP_DEPENDENCY_CEILING: usize = 24;

/// The shell layer: the crates that may link what owns threads, sockets and OS
/// windows (`feed`, `gateway`, `platform`), and that [`APP_DEPENDENCY_CEILING`]
/// counts as one. `ui-egui` keeps egui painting, widgets and input; the shell's
/// non-egui wiring (threads, feed links, the control listener, OS calls) is
/// the layer's too, and moves into `shell-runtime`, which never links the UI
/// toolkit: its membership is one entry here. Everything below the layer
/// stays headless, and the one-way direction holds inside it as well.
pub const SHELL_LAYER: &[&str] = &["ui-egui", "shell-runtime"];

/// What a `feed-*` venue crate may reach, and nothing else. A feed produces
/// trades; it links the vocabulary of a trade and of a book, and the source
/// vocabulary's symbol rules (a perpetual's `.p`) the config document checks
/// with, and no more — and no feed may depend on another feed.
const FEEDS_MAY_REACH: &[&str] = &["engine", "orderbook", "sources"];

/// The crates only the named crates may link, in any dependency table. Ranks
/// order the graph but let any higher crate reach any lower one; this keeps
/// the leaves unlinked and the window's, the feed host's and the control
/// gateway's exceptions where `CLAUDE.md` puts them: in the [`SHELL_LAYER`].
/// A name ending in `*` covers every crate it prefixes.
const CONSUMED_ONLY_BY: &[(&str, &[&str])] = &[
    ("ui-egui", &[]),
    ("backtest", &[]),
    ("guards", &[]),
    ("cli", &[]),
    ("mcp", &[]),
    ("platform", SHELL_LAYER),
    ("feed", SHELL_LAYER),
    ("gateway", SHELL_LAYER),
    // QuickJS is C and does not build for wasm32, so no crate on CI's wasm32
    // list may link it; the core reaches JavaScript through the `ScriptRuntime`
    // port in `indicators`.
    ("script-js", &["shell-runtime"]),
    ("broker-mt5", &["ui-egui", "feed"]),
    ("broker-plugin", &["feed"]),
    ("feed-*", &["ui-egui", "feed"]),
];

/// The only crates that may link `pine`, in any dependency table. Pine imports
/// and runs TradingView indicators; alarms, strategies, our own indicators and
/// trading locks are JavaScript (ADR 0005). The list only shrinks: a crate
/// named here that no longer links `pine` is a finding too, so its line is
/// deleted with the last edge.
const PINE_CONSUMERS: &[&str] = &["chart", "control-wire"];

/// A crate's rank, if [`RANK`] names it.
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

/// The rule the guards' own manifest answers to.
const RULE_GUARDS_DEPEND_ON_NOTHING: &str =
    "CLAUDE.md: Architecture, `guards` has no dependencies at all";

/// The rule a coverage finding cites: `CLAUDE.md` names every crate, and the
/// architecture list is what a reader is pointed at.
const RULE_CRATE_LIST: &str = "CLAUDE.md: Architecture, the crate list";

/// The rule a dev-only finding cites.
const RULE_DEV_ONLY: &str =
    "CLAUDE.md: Architecture, leaves stay leaves and `test-support` is dev-only";

/// The rule a dev-only-feature finding cites.
const RULE_DEV_ONLY_FEATURES: &str =
    "docs/architecture/decisions/0001-shell-layer-and-painter-extraction.md: Safety fences for R1";

/// The rule a restricted-consumer finding cites.
const RULE_CONSUMERS: &str = "CLAUDE.md: Architecture, leaves stay leaves and the `feed`, `gateway` and `platform` exceptions";

/// The rule a Pine-consumer finding cites.
const RULE_PINE: &str =
    "docs/architecture/decisions/0005-javascript-for-scripts-pine-for-imported-indicators.md";

/// Where the cap on `ui-egui` is written: the constant is the rule.
const RULE_APP_CEILING: &str = "crates/guards/src/graph.rs: APP_DEPENDENCY_CEILING";

/// Where a third-party version may be stated. Not prose anywhere: the root
/// manifest's own table is the rule.
const RULE_WORKSPACE_DEPENDENCIES: &str = "Cargo.toml: [workspace.dependencies]";

/// Where a crate's lint strictness comes from, for the same reason.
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

/// What the guard asks for when the Pine allowlist and the manifests disagree.
pub const REMEDY_PINE: &str = "Pine only imports and runs TradingView indicators; alarms, strategies, our own \
     indicators and trading locks are JavaScript. A new crate may not link `pine`: write the \
     script in JavaScript, or read an imported indicator's value through the crate that runs it. \
     A crate in `PINE_CONSUMERS` (`crates/guards/src/graph.rs`) that no longer links `pine` \
     leaves the list: delete its line.";

/// What the guard asks for when test code would ship.
pub const REMEDY_DEV_ONLY: &str = "A dev-only crate holds test code a shipped binary must never carry, so a manifest may \
     name it only under `[dev-dependencies]` (or a target's dev table). Move the entry there; \
     if production code needs what it holds, that code belongs in a crate that ships. \
     `DEV_ONLY` in `crates/guards/src/graph.rs` is the list.";

/// What the guard asks for when a test-only feature could ship.
pub const REMEDY_DEV_ONLY_FEATURES: &str = "A crate's test-only feature is turned on outside a \
     `[dev-dependencies]` table, and a workspace build unifies features, so the shipped binary \
     would carry its test seams. Name the feature from `[dev-dependencies]` alone; if production \
     code needs what it holds, that code is not test-only. `DEV_ONLY_FEATURES` in \
     `crates/guards/src/graph.rs` is the list.";

/// What the guard asks for when the guards crate gains a dependency.
pub const REMEDY_GUARDS_DEPEND_ON_NOTHING: &str = "The guards crate declares a dependency. Its \
     dependency tables stay empty, sibling and third-party alike, so `cargo test -p \
     quantick-guards` builds nothing else and answers in seconds. Remove the entry and write \
     what it gave by hand, as the manifest reader in `crates/guards/src/manifest.rs` does.";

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
pub const EXEMPTIONS_FILE: &str = crate::guard_manifest::MANIFEST_FILE;
pub const EXEMPTIONS_SECTION: &str = "single-consumer";

/// What the guard asks for when a crate has one consumer and no exemption.
pub const REMEDY_SINGLE_CONSUMER: &str = "A crate linked by exactly one other workspace crate is \
    that crate with a manifest: it moved lines without drawing a boundary anything else can \
    reuse. Give it a second shipped consumer (backtest, the bot, another domain crate), fold it \
    back into its consumer, or sign for it with one `<crate> <reason>` line in the \
    [single-consumer] section of crates/guards/manifest.txt saying why one consumer is the \
    design. A shell-layer crate (`SHELL_LAYER` in crates/guards/src/graph.rs) that only \
    `ui-egui` links is that design, not a fold-back case: its second consumer is the next \
    shell, so sign for it with that reason.";

/// What the guard asks for when an exemption line is malformed or stale.
pub const REMEDY_EXEMPTION: &str = "Every line in the [single-consumer] section of \
    crates/guards/manifest.txt is blank, a `#` comment, or `<crate> <reason>`: a directory \
    under crates/ with exactly one shipped consumer, and why. An exemption for a crate that is \
    gone, or no longer has exactly one consumer, permits nothing — delete the line.";

/// Every violation of the crate graph and of manifest hygiene, and every
/// unsigned single-consumer crate.
pub fn check(root: &Path) -> Vec<Finding> {
    let mut findings = check_against(root, APP_DEPENDENCY_CEILING);
    findings.extend(unsigned_consumers(root));
    findings.extend(only_the_allowlist_links_pine(&crate_manifests(root)));
    findings
}

fn check_against(root: &Path, app_ceiling: usize) -> Vec<Finding> {
    let (manifests, missed) = read_manifests(root);
    let mut findings: Vec<Finding> = missed.iter().map(Missed::finding).collect();
    findings.extend(feeds_reach_the_domain_only(&manifests));
    findings.extend(restricted_crates_keep_their_consumers(&manifests));
    findings.extend(dev_only_crates_stay_in_dev_tables(&manifests));
    findings.extend(dev_only_features_stay_in_dev_tables(&manifests));
    findings.extend(nothing_depends_upwards(&manifests));
    findings.extend(the_guards_depend_on_nothing(&manifests));
    findings.extend(every_crate_is_ranked(&manifests));
    findings.extend(the_top_stays_under_its_ceiling(&manifests, app_ceiling));
    findings.extend(the_architecture_list_names_every_crate(root, &manifests));
    findings.extend(versions_live_in_the_root_manifest(&manifests));
    findings.extend(every_crate_inherits_the_lints(&manifests));
    findings
}

/// The same checks narrowed to one file, for the edit-time hook.
///
/// A manifest edit is the only way to move an edge or a consumer, and
/// `CLAUDE.md` and the exemptions are the only other files this guard reads —
/// so those are the paths that answer.
/// The whole-repo checks run either way: they are a few string comparisons over
/// a dozen small files, and narrowing them would risk the hook and the scan
/// disagreeing, which is the one thing a per-file mode must never do.
pub fn check_file(root: &Path, relative: &str) -> Vec<Finding> {
    if !in_scope(relative) {
        return Vec::new();
    }
    check(root)
}

/// Whether a workspace-relative path is one this guard reads.
///
/// The root `Cargo.toml` is here although no check reads its tables, and that
/// is deliberate rather than an oversight: moving a version into
/// `[workspace.dependencies]` is how a caller *fixes* a
/// [`RULE_WORKSPACE_DEPENDENCIES`] finding, and an author who edits the root
/// and is told nothing cannot tell a fix from a no-op. The edit re-runs the
/// checks over the crates, where the finding they were fixing lives, and
/// watching it disappear is the answer they came for.
fn in_scope(relative: &str) -> bool {
    relative == "CLAUDE.md"
        || relative == "Cargo.toml"
        || relative == EXEMPTIONS_FILE
        || (relative.starts_with("crates/") && relative.ends_with("/Cargo.toml"))
}

/// One crate's manifest: the directory name, the text and what it depends on.
pub(crate) struct Manifest {
    /// The directory under `crates/`, which is how every rule names a crate.
    pub(crate) name: String,
    /// The manifest as written.
    text: String,
    /// Every dependency it declares, in any table and any shape cargo
    /// accepts, read by [`manifest`] with workspace inheritance resolved.
    dependencies: Vec<Dependency>,
}

/// Every crate manifest under `crates/` that reads, sorted by name so the
/// findings come out in the same order on every platform. [`check`] reports
/// the ones that do not, through [`read_manifests`].
pub(crate) fn crate_manifests(root: &Path) -> Vec<Manifest> {
    read_manifests(root).0
}

/// [`crate_manifests`], and each path that kept a crate out of it. A folder
/// with no `Cargo.toml` is no crate, so it is neither.
fn read_manifests(root: &Path) -> (Vec<Manifest>, Vec<Missed>) {
    let mut manifests = Vec::new();
    let (folders, mut missed) = walk::folders(root, "crates");
    let workspace = manifest::workspace_table(root);
    for folder in folders {
        let file = format!("{folder}/Cargo.toml");
        let text = match fs::read_to_string(root.join(&file)) {
            Ok(text) => text,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => continue,
            Err(error) => {
                missed.push(Missed::unread(&file, &error));
                continue;
            }
        };
        let dependencies = manifest::dependencies(&text, &workspace);
        manifests.push(Manifest {
            name: folder["crates/".len()..].to_owned(),
            text,
            dependencies,
        });
    }
    manifests.sort_by(|a, b| a.name.cmp(&b.name));
    (manifests, missed)
}

/// The sibling crates a manifest depends on, by directory name.
///
/// Read through [`manifest`] rather than by scanning raw lines for the
/// literal `path = "../`: a valid `path="../pine"` has no spaces around its
/// `=` and would yield no dependency at all — a reverse edge passing green,
/// the silent pass [`REMEDY_COVERAGE`] itself warns about. The one parser also
/// sees a sub-table, a rename and an edge inherited from the workspace, so
/// every rule here reads the same edges.
///
/// Sorted and deduplicated: a crate a manifest names in two tables (a plain
/// entry and a dev entry asking for a feature) is one edge.
fn path_dependencies(manifest: &Manifest) -> Vec<String> {
    siblings(manifest.dependencies.iter())
}

/// The sibling crates a manifest ships with: entries of its plain and target
/// tables that are not optional, each once. What [`APP_DEPENDENCY_CEILING`]
/// counts.
fn shipped_path_dependencies(manifest: &Manifest) -> Vec<String> {
    siblings(
        manifest
            .dependencies
            .iter()
            .filter(|dependency| dependency.is_production() && !dependency.is_optional()),
    )
}

/// The siblings `dependencies` point at, sorted, each once.
fn siblings<'a>(dependencies: impl Iterator<Item = &'a Dependency>) -> Vec<String> {
    let mut siblings: Vec<String> = dependencies
        .filter_map(|dependency| dependency.sibling.clone())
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
        .flat_map(shipped_path_dependencies)
        .filter(|dependency| !layer.contains(&dependency.as_str()))
        .collect()
}

/// A feed produces trades and links nothing else — and no feed depends on
/// another feed.
fn feeds_reach_the_domain_only(manifests: &[Manifest]) -> Vec<Finding> {
    let mut findings = Vec::new();
    for manifest in manifests {
        if !manifest.name.starts_with("feed-") {
            continue;
        }
        for dependency in path_dependencies(manifest) {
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

/// Every crate [`CONSUMED_ONLY_BY`] restricts is linked, in any table, only
/// by the crates it names.
fn restricted_crates_keep_their_consumers(manifests: &[Manifest]) -> Vec<Finding> {
    let mut findings = Vec::new();
    for manifest in manifests {
        for dependency in path_dependencies(manifest) {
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

/// Only [`PINE_CONSUMERS`] link `pine`, and each of them still does.
fn only_the_allowlist_links_pine(manifests: &[Manifest]) -> Vec<Finding> {
    let mut findings = Vec::new();
    let mut linked = BTreeSet::new();
    for manifest in manifests {
        if !path_dependencies(manifest).iter().any(|dep| dep == "pine") {
            continue;
        }
        linked.insert(manifest.name.as_str());
        if !PINE_CONSUMERS.contains(&manifest.name.as_str()) {
            findings.push(Finding::new(
                format!(
                    "crates/{}/Cargo.toml: depends on `pine`, which only `{}` may link — {RULE_PINE}",
                    manifest.name,
                    PINE_CONSUMERS.join("`, `")
                ),
                REMEDY_PINE,
            ));
        }
    }
    for name in PINE_CONSUMERS {
        if !linked.contains(name) {
            findings.push(Finding::new(
                format!(
                    "crates/{name}/Cargo.toml: listed in `PINE_CONSUMERS` but no longer links `pine` — delete the line — {RULE_PINE}"
                ),
                REMEDY_PINE,
            ));
        }
    }
    findings
}

/// Every crate [`DEV_ONLY`] names is linked from a dev table alone.
fn dev_only_crates_stay_in_dev_tables(manifests: &[Manifest]) -> Vec<Finding> {
    let mut findings = Vec::new();
    for manifest in manifests {
        let shipped: Vec<String> = siblings(
            manifest
                .dependencies
                .iter()
                .filter(|dependency| dependency.is_non_dev()),
        )
        .into_iter()
        .filter(|dependency| DEV_ONLY.contains(&dependency.as_str()))
        .collect();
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

/// The test-only features [`DEV_ONLY_FEATURES`] names for `krate`.
fn dev_only_features(krate: &str) -> &'static [&'static str] {
    DEV_ONLY_FEATURES
        .iter()
        .find(|(name, _)| *name == krate)
        .map_or(&[], |(_, features)| *features)
}

/// Every [`DEV_ONLY_FEATURES`] feature is turned on from a dev table alone:
/// never by a plain, target or build dependency entry, never from another
/// crate's `[features]` table, and never by the crate's own `default`.
fn dev_only_features_stay_in_dev_tables(manifests: &[Manifest]) -> Vec<Finding> {
    let mut findings = Vec::new();
    let mut found = |manifest: &str, krate: &str, feature: &str, place: &str| {
        findings.push(Finding::new(
            format!(
                "crates/{manifest}/Cargo.toml: turns on `{krate}`'s test-only feature \
                 `{feature}` {place}, outside `[dev-dependencies]`, so a workspace build would \
                 ship it — {RULE_DEV_ONLY_FEATURES}"
            ),
            REMEDY_DEV_ONLY_FEATURES,
        ));
    };
    for manifest in manifests {
        for dependency in manifest.dependencies.iter().filter(|d| d.is_non_dev()) {
            let Some(krate) = &dependency.sibling else {
                continue;
            };
            for feature in &dependency.features {
                if dev_only_features(krate).contains(&feature.as_str()) {
                    found(&manifest.name, krate, feature, "from a dependency table");
                }
            }
        }
        for (name, value) in manifest::entries_in(&manifest.text, |header| header == "[features]") {
            for listed in value.split('"').skip(1).step_by(2) {
                for (krate, features) in DEV_ONLY_FEATURES {
                    let own = manifest.name == *krate && name == "default";
                    let named = listed.split_once('/').and_then(|(dependency, feature)| {
                        names_crate(manifest, dependency.trim_end_matches('?'), krate)
                            .then_some(feature)
                    });
                    let feature = if own { Some(listed) } else { named };
                    if let Some(feature) = feature.filter(|f| features.contains(f)) {
                        found(&manifest.name, krate, feature, "from a `[features]` table");
                    }
                }
            }
        }
    }
    findings
}

/// Whether `name`, as a `[features]` entry spells a dependency before its
/// `/`, is `krate`: the key of an entry that resolves to it, a rename
/// included, or its own package name.
fn names_crate(manifest: &Manifest, name: &str, krate: &str) -> bool {
    name == format!("quantick-{krate}")
        || manifest.dependencies.iter().any(|dependency| {
            dependency.key == name && dependency.sibling.as_deref() == Some(krate)
        })
}

/// Every edge a ranked crate declares, in any dependency table, points at a
/// crate of a strictly lower rank.
fn nothing_depends_upwards(manifests: &[Manifest]) -> Vec<Finding> {
    let mut findings = Vec::new();
    for manifest in manifests {
        // An unranked crate is `every_crate_is_ranked`'s finding, on either end.
        let Some(own) = rank_of(&manifest.name) else {
            continue;
        };
        for dependency in path_dependencies(manifest) {
            let Some(theirs) = rank_of(&dependency) else {
                // A crate under `crates/` without a rank is reported once, as
                // that crate; a path that leads to no crate here is this one's.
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

/// The guards crate declares no dependency in any table, sibling or
/// third-party: [`RANK`] keeps siblings out at rank 0, and this keeps the rest.
fn the_guards_depend_on_nothing(manifests: &[Manifest]) -> Vec<Finding> {
    manifests
        .iter()
        .filter(|manifest| manifest.name == "guards")
        .flat_map(|manifest| &manifest.dependencies)
        .map(|dependency| {
            Finding::new(
                format!(
                    "crates/guards/Cargo.toml: depends on `{}` — {RULE_GUARDS_DEPEND_ON_NOTHING}",
                    dependency.package
                ),
                REMEDY_GUARDS_DEPEND_ON_NOTHING,
            )
        })
        .collect()
}

/// A crate without a rank is not a failure in the checks above — it is simply
/// unguarded, which looks green and is worse. This is the reminder.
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

/// [`TOP_OF_THE_GRAPH`]'s layer ships with exactly as many sibling crates as
/// its ceiling allows: more fails, and fewer asks for the lower number.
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

/// Every crate is named in `CLAUDE.md`'s architecture section.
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

/// Whether a name `CLAUDE.md` writes in backticks covers `krate`: the crate's
/// own name, or a family glob such as `control-*` naming every crate that
/// starts with its prefix. A glob's prefix ends in `-`, so no stray `*` span
/// can cover the whole workspace.
pub(crate) fn covers(name: &str, krate: &str) -> bool {
    name == krate
        || name
            .strip_suffix('*')
            .is_some_and(|prefix| prefix.ends_with('-') && krate.starts_with(prefix))
}

/// The keys by which a dependency pins its own source, rather than inheriting
/// one. `version` is the common case; the others are how a dependency escapes
/// the registry entirely, and a third-party crate pinned to a git revision
/// outside the root manifest is the same drift wearing different clothes.
const SOURCE_PINNING_KEYS: &[&str] = &["version", "git", "tag", "rev", "branch", "path"];

/// A third-party source is stated in the root manifest and inherited here.
fn versions_live_in_the_root_manifest(manifests: &[Manifest]) -> Vec<Finding> {
    let mut findings = Vec::new();
    for manifest in manifests {
        for dependency in &manifest.dependencies {
            // The `quantick-*` crates depend on each other by path and state
            // no version, which is the point: the checks above read exactly
            // those lines to enforce the one-way direction. Key and crate
            // both decide, so a key cannot pass a third-party pin off as a
            // sibling. A sibling renamed to another key may state its path,
            // into `crates/`, and nothing else.
            let internal = dependency.package.starts_with("quantick-");
            if internal && dependency.key.starts_with("quantick-") {
                continue;
            }
            let into_crates = dependency
                .sibling
                .as_deref()
                .is_some_and(|sibling| !sibling.starts_with("../"));
            let (name, value) = (&dependency.key, &dependency.value);
            // A bare `foo = "1"`, or an inline table carrying any key by which
            // a dependency pins its own source, states outside the root what
            // only the root may state.
            let pins_its_own_source = value.starts_with('"')
                || SOURCE_PINNING_KEYS
                    .iter()
                    .filter(|key| !(internal && into_crates && **key == "path"))
                    .any(|key| {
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

/// Every crate is checked at the workspace's strictness.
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

/// Every crate under `crates/`, by directory name, with the other crates
/// whose shipped dependencies name it by path — sorted both ways.
///
/// Read from the manifests rather than from [`RANK`]: the table says what a
/// crate *may* reach, and a crate with one consumer is a fact about what the
/// workspace actually links. Dev and build dependencies are not consumers
/// (see [`Dependency::is_production`]), and a crate never consumes itself.
pub fn consumers(root: &Path) -> Vec<(String, Vec<String>)> {
    let manifests = crate_manifests(root);
    manifests
        .iter()
        .map(|target| {
            let by: Vec<String> = manifests
                .iter()
                .filter(|consumer| consumer.name != target.name)
                .filter(|consumer| {
                    consumer.dependencies.iter().any(|dependency| {
                        dependency.is_production()
                            && dependency.sibling.as_deref() == Some(target.name.as_str())
                    })
                })
                .map(|consumer| consumer.name.clone())
                .collect();
            (target.name.clone(), by)
        })
        .collect()
}

/// Every crate with exactly one shipped consumer, with that consumer, sorted.
/// [`crate::report`] prints it row by row: the list is the finding, and a
/// crate signed for in the change that added it is named there, not only in
/// the exemption file's diff.
pub fn single_consumers(root: &Path) -> Vec<(String, String)> {
    consumers(root)
        .into_iter()
        .filter_map(|(krate, by)| match by.as_slice() {
            [only] => Some((krate, only.clone())),
            _ => None,
        })
        .collect()
}

/// Every single-consumer crate without an exemption, and every exemption
/// that is malformed or permits nothing. A malformed line is a finding and no
/// exemption, so a typo can never widen the list.
fn unsigned_consumers(root: &Path) -> Vec<Finding> {
    let read = exemption::read(
        root,
        EXEMPTIONS_FILE,
        EXEMPTIONS_SECTION,
        REMEDY_EXEMPTION,
        &|_| None,
    );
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
/// [`crate::report`] prints it, so a merge that widened the graph shows up as a
/// moved number.
pub fn edges(root: &Path) -> usize {
    crate_manifests(root)
        .iter()
        .map(|manifest| path_dependencies(manifest).len())
        .sum()
}

/// The longest chain of path edges the manifests declare: the depth [`RANK`]
/// has to fit. [`crate::report`] prints it.
///
/// A cycle, which `nothing_depends_upwards` already reports, is cut where the
/// walk meets it again rather than followed forever.
pub fn max_depth(root: &Path) -> usize {
    let graph: BTreeMap<String, Vec<String>> = crate_manifests(root)
        .into_iter()
        .map(|manifest| {
            let below = path_dependencies(&manifest);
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

/// The longest chain below `krate`, memoised in `depths`; `walking` holds the
/// chain being walked, so a cycle ends the walk instead of recursing.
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
