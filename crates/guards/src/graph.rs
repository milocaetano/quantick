//! What the crate manifests are required to say, checked against them.
//!
//! - **Direction.** Every edge points to a crate of a lower [`RANK`]; a feed links the domain only,
//!   a restricted crate only its named consumers, and `guards` nothing at all. Test code and
//!   test-only features stay in dev tables. Every crate has a rank and is named in `CLAUDE.md`'s
//!   architecture section, and the shell layer's links stay within [`APP_DEPENDENCY_CEILING`].
//! - **Versions and lints.** A third-party version and its features are stated once, in the root
//!   manifest's `[workspace.dependencies]`, and inherited; so are the workspace lints.
//! - **Single consumers.** A crate exactly one other crate links is signed for: it fails unless its
//!   [`RANK`] row gives a [`Crate::one_consumer`] reason, and a reason on a crate that no longer has
//!   exactly one consumer is itself a finding. A consumer is a shipped dependency ([`consumers`]),
//!   so a test line cannot buy the exemption.
//!
//! Every direction and manifest-hygiene finding names the sentence it enforces: `CLAUDE.md`'s
//! *Architecture* section for most; [`APP_DEPENDENCY_CEILING`] for the cap on `ui-egui`; ADR 0001's
//! fence for the test-only features; and the root `Cargo.toml`'s `[workspace.dependencies]` and
//! `[workspace.lints]` for manifest hygiene.
//!
//! Every check reads dependencies through `crate::manifest`, one parser for every shape cargo
//! accepts, so no check can see an edge another misses.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::Path;

use crate::Finding;
use crate::manifest::{self, Dependency};
use crate::plugin_folders;
use crate::walk::{self, Missed};

/// What a crate is: which scans read it and which dependency tables may name it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// The shell-layer crate that paints: it owns the UI toolkit and is told the time.
    Window,
    /// A shell-layer crate that may own threads, a runtime and the wall clock, never the UI toolkit.
    ShellRuntime,
    /// Named by `CLAUDE.md`'s headless sentence: no UI, async, thread or wall clock.
    Headless,
    /// Test code: a manifest may name it only in a `[dev-dependencies]` table.
    DevOnly,
    /// Outside the headless rule: a feed, a venue, a socket or OS owner, or a tool.
    Unscanned,
}

/// Whether CI checks a crate for `wasm32-unknown-unknown`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Target {
    Wasm,
    Native,
}

/// The crates that may link a restricted one.
#[derive(Debug, Clone, Copy)]
enum Consumers {
    /// Every crate of the [`shell_layer`].
    Shell,
    Named(&'static [&'static str]),
}

use Consumers::{Named, Shell};
use Kind::{DevOnly, Headless, ShellRuntime, Unscanned, Window};
use Target::{Native, Wasm};

/// Every fact the guards and CI hold about one crate.
#[derive(Debug, Clone, Copy)]
pub struct Crate {
    /// The directory under `crates/`.
    pub name: &'static str,
    rank: u8,
    pub kind: Kind,
    pub target: Target,
    consumed_only_by: Option<Consumers>,
    one_consumer: Option<&'static str>,
    test_features: &'static [&'static str],
    /// Whether its production source writes the trader's files, so [`crate::durable_write`] reads it.
    pub writes_files: bool,
}

impl Crate {
    const fn new(name: &'static str, rank: u8, kind: Kind, target: Target) -> Self {
        Self {
            name,
            rank,
            kind,
            target,
            consumed_only_by: None,
            one_consumer: None,
            test_features: &[],
            // A raw write that moves inside the shell layer stays in view.
            writes_files: matches!(kind, Window | ShellRuntime),
        }
    }

    /// Only these crates may link it, in any dependency table. Ranks let any higher crate reach
    /// any lower one; this keeps the leaves unlinked and `CLAUDE.md`'s exceptions in place.
    const fn consumed_only_by(mut self, consumers: Consumers) -> Self {
        self.consumed_only_by = Some(consumers);
        self
    }

    /// Signs for a crate exactly one other crate ships with: why one consumer is the design.
    const fn one_consumer(mut self, reason: &'static str) -> Self {
        assert!(!reason.trim_ascii().is_empty(), "sign with a reason");
        self.one_consumer = Some(reason);
        self
    }

    /// Features only a test build may turn on. A workspace build unifies features, so one named
    /// outside a dev table would compile test seams into the shipped binary (ADR 0001).
    const fn test_features(mut self, features: &'static [&'static str]) -> Self {
        self.test_features = features;
        self
    }

    const fn writes_files(mut self) -> Self {
        self.writes_files = true;
        self
    }
}

/// The one table of crates: rank, [`Kind`], wasm [`Target`], and what only some crates have. A new
/// crate adds one row here; every other list in the guards and CI is read from it.
///
/// A crate may depend by path, in any dependency table (dev, build and target ones included), only
/// on a crate of a strictly lower rank, so no edge can point up or sideways and no cycle can form.
/// Each rank is the longest chain of edges below the crate today, so the top rank is the graph's
/// depth. Rank 0 links no sibling at all: `guards` has to answer before anything is built, and
/// `platform` keeps domain types and the UI toolkit out of the OS-window calls.
///
/// The `feed-*` crates' consumers are [`FEED_HOSTS`], by prefix.
pub const RANK: &[Crate] = &[
    Crate::new("ui-egui", 9, Window, Native).consumed_only_by(Named(&[])),
    Crate::new("shell-runtime", 8, ShellRuntime, Native)
        .test_features(&["test-support"])
        .one_consumer("the shell layer's non-egui runtime; its second consumer is the next shell"),
    // The second shell over the core: it links session and control-handlers, so it sits above them.
    Crate::new("cli", 7, Headless, Native).consumed_only_by(Named(&[])),
    Crate::new("gateway", 7, Unscanned, Native)
        .consumed_only_by(Shell)
        .one_consumer("only the shell runtime opens sockets, behind `ControlAccess`"),
    Crate::new("ui-model", 7, Headless, Wasm),
    Crate::new("control-handlers", 6, Headless, Wasm),
    Crate::new("control-wire", 5, Headless, Wasm),
    Crate::new("session", 5, Headless, Wasm).test_features(&["test-support"]),
    Crate::new("backtest", 4, Unscanned, Wasm).consumed_only_by(Named(&[])),
    // Above `plugin-conformance`, whose reference plugin its tests start.
    Crate::new("feed", 4, Unscanned, Native).consumed_only_by(Shell),
    Crate::new("drawings", 4, Headless, Wasm).writes_files(),
    Crate::new("stores", 4, Headless, Wasm).writes_files(),
    Crate::new("chart", 3, Headless, Wasm),
    Crate::new("paper", 3, Headless, Wasm).writes_files(),
    Crate::new("plugin-conformance", 3, DevOnly, Native),
    // QuickJS is C and does not build for wasm32, so no `Wasm` crate may link it; the core reaches
    // JavaScript through the `ScriptRuntime` port in `indicators`.
    Crate::new("script-js", 3, Headless, Native)
        .consumed_only_by(Named(&["shell-runtime"]))
        .one_consumer("the shell injects the engine, the core keeps the `ScriptRuntime` port"),
    Crate::new("strategy", 3, Headless, Wasm).writes_files(),
    Crate::new("alerts", 2, Headless, Wasm),
    Crate::new("broker-mt5", 2, Unscanned, Native)
        .consumed_only_by(Named(&["ui-egui", "feed"]))
        .one_consumer("an execution venue behind the trading port, run by the feed host"),
    Crate::new("broker-plugin", 2, Headless, Native)
        .consumed_only_by(Named(&["feed", "plugin-conformance"]))
        .one_consumer("an execution venue behind the trading port, run by the feed host"),
    Crate::new("chart-interaction", 2, Headless, Wasm),
    Crate::new("feed-binance", 2, Unscanned, Native).one_consumer(VENUE),
    Crate::new("feed-hyperliquid", 2, Unscanned, Native).one_consumer(VENUE),
    Crate::new("feed-plugin", 2, Unscanned, Native).one_consumer(VENUE),
    Crate::new("mcp", 2, Unscanned, Native).consumed_only_by(Named(&[])),
    Crate::new("orderflow", 2, Headless, Wasm),
    Crate::new("script-lint", 2, Headless, Native),
    Crate::new("sim", 2, Headless, Wasm),
    Crate::new("control-host", 1, Headless, Wasm),
    Crate::new("control-local", 1, Headless, Native),
    Crate::new("feed-mt5", 1, Unscanned, Native).one_consumer(VENUE),
    Crate::new("indicators", 1, Headless, Wasm),
    Crate::new("orderflow-core", 1, Headless, Native),
    Crate::new("replay", 1, Headless, Wasm),
    Crate::new("sources", 1, Headless, Wasm),
    Crate::new("trading", 1, Headless, Wasm),
    Crate::new("workspace", 1, Headless, Wasm).writes_files(),
    Crate::new("appearance", 0, Headless, Wasm),
    Crate::new("backpressure", 0, Headless, Wasm),
    Crate::new("control", 0, Headless, Wasm),
    Crate::new("engine", 0, Headless, Wasm),
    Crate::new("guards", 0, Unscanned, Native).consumed_only_by(Named(&[])),
    Crate::new("layers", 0, Headless, Wasm),
    Crate::new("operability", 0, Headless, Wasm),
    Crate::new("orderbook", 0, Headless, Wasm),
    Crate::new("platform", 0, Unscanned, Native).consumed_only_by(Shell),
    Crate::new("plugin-api", 0, Headless, Wasm),
    Crate::new("plugin-protocol", 0, Headless, Native),
    Crate::new("test-support", 0, DevOnly, Native),
];

/// Why every `feed-*` crate has one consumer.
const VENUE: &str = "a venue adapter: the feed host is the only runtime a venue may run in";

/// The crates that may link a `feed-*` venue.
const FEED_HOSTS: &[&str] = &["feed"];

/// The crate whose shipped sibling dependencies are capped.
const TOP_OF_THE_GRAPH: &str = "ui-egui";

/// How many sibling crates `ui-egui` may ship with: non-optional path entries of
/// its plain and target tables, never dev or build ones.
///
/// Going over is a finding; a number that fell asks for nothing. A crate only a test needs goes to
/// `[dev-dependencies]`; one only a harness needs is optional.
///
/// What is counted is the whole [`shell_layer`]'s reach outside itself: every sibling any
/// shell-layer crate ships with, once, less the layer's own crates. So moving wiring from `ui-egui`
/// into a shell-layer crate moves its links with it and changes no number.
pub const APP_DEPENDENCY_CEILING: usize = 24;

/// What a `feed-*` venue crate may reach, and nothing else. A feed produces
/// trades; it links the vocabulary of a trade and of a book, and the source
/// vocabulary's symbol rules (a perpetual's `.p`) the config document checks
/// with, and no more — and no feed may depend on another feed.
const FEEDS_MAY_REACH: &[&str] = &["engine", "orderbook", "sources"];

/// A crate's row in [`RANK`], if it has one.
pub fn row(krate: &str) -> Option<&'static Crate> {
    RANK.iter().find(|row| row.name == krate)
}

/// The row of the crate whose `src/` holds a workspace-relative path.
pub fn row_of_source(relative: &str) -> Option<&'static Crate> {
    let (name, rest) = relative.strip_prefix("crates/")?.split_once('/')?;
    rest.starts_with("src/").then(|| row(name))?
}

/// A crate's rank, if [`RANK`] names it.
fn rank_of(krate: &str) -> Option<u8> {
    row(krate).map(|row| row.rank)
}

/// The names of the crates `wanted` accepts, in table order.
pub fn names(wanted: impl Fn(&Crate) -> bool) -> Vec<&'static str> {
    RANK.iter()
        .filter(|row| wanted(row))
        .map(|row| row.name)
        .collect()
}

/// The shell layer: the crates that may link what owns threads, sockets and OS windows (`feed`,
/// `gateway`, `platform`), and that [`APP_DEPENDENCY_CEILING`] counts as one. Everything below it
/// stays headless, and the one-way direction holds inside it as well.
pub fn shell_layer() -> Vec<&'static str> {
    names(|row| matches!(row.kind, Window | ShellRuntime))
}

/// The only crates that may link `krate`, if it is restricted. A `feed-*` crate is by its name
/// alone, so a venue with no row yet is covered too.
fn allowed_consumers(krate: &str) -> Option<Vec<&'static str>> {
    if krate.starts_with("feed-") {
        return Some(FEED_HOSTS.to_vec());
    }
    Some(match row(krate)?.consumed_only_by? {
        Shell => shell_layer(),
        Named(names) => names.to_vec(),
    })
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
     the shell layer opens. Remove the edge and reach the capability through a port the lower \
     crate defines. `consumed_only_by` on the crate's row of `RANK` in \
     `crates/guards/src/graph.rs` says who may.";

/// What the guard asks for when test code would ship.
pub const REMEDY_DEV_ONLY: &str = "A dev-only crate holds test code a shipped binary must never carry, so a manifest may \
     name it only under `[dev-dependencies]` (or a target's dev table). Move the entry there; \
     if production code needs what it holds, that code belongs in a crate that ships. \
     The crate's `DevOnly` row of `RANK` in `crates/guards/src/graph.rs` says so.";

/// What the guard asks for when a test-only feature could ship.
pub const REMEDY_DEV_ONLY_FEATURES: &str = "A crate's test-only feature is turned on outside a \
     `[dev-dependencies]` table, and a workspace build unifies features, so the shipped binary \
     would carry its test seams. Name the feature from `[dev-dependencies]` alone; if production \
     code needs what it holds, that code is not test-only. `test_features` on the crate's row of \
     `RANK` in `crates/guards/src/graph.rs` names it.";

/// What the guard asks for when the guards crate gains a dependency.
pub const REMEDY_GUARDS_DEPEND_ON_NOTHING: &str = "The guards crate declares a dependency. Its \
     dependency tables stay empty, sibling and third-party alike, so `cargo test -p \
     quantick-guards` builds nothing else and answers in seconds. Remove the entry and write \
     what it gave by hand, as the manifest reader in `crates/guards/src/manifest.rs` does.";

/// What the guard asks for when a crate has no rank at all.
pub const REMEDY_COVERAGE: &str = "A crate is not covered by the dependency table, so the one-way direction is unenforced for \
     it — which looks green and is worse than a failure. Give it a row in `RANK` in \
     `crates/guards/src/graph.rs`, above everything it depends on and below everything that \
     depends on it, and name it in `CLAUDE.md`'s architecture section.";

/// What the guard asks for when `ui-egui` ships with more siblings than its cap.
pub const REMEDY_CEILING_OVER: &str = "`ui-egui` ships with more sibling crates than `APP_DEPENDENCY_CEILING` in \
     `crates/guards/src/graph.rs` allows. Move a crate only tests use to `[dev-dependencies]`, \
     make one only a harness uses optional behind its feature, or move the code that needs it \
     into a crate below the shell layer. The count is the whole shell layer's links outside \
     itself, so moving code between shell-layer crates never pays for a link. The ceiling is \
     never raised.";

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

/// What the guard asks for when a crate has one consumer and no exemption.
pub const REMEDY_SINGLE_CONSUMER: &str = "A crate linked by exactly one other workspace crate is \
    that crate with a manifest: it moved lines without drawing a boundary anything else can \
    reuse. Give it a second shipped consumer (backtest, the bot, another domain crate), fold it \
    back into its consumer, or sign for it with `.one_consumer(<reason>)` on its row of `RANK` \
    in crates/guards/src/graph.rs saying why one consumer is the design. A shell-layer crate \
    that only `ui-egui` links is that design, not a fold-back case: its second consumer is the \
    next shell, so sign for it with that reason.";

/// What the guard asks for when a signature permits nothing.
pub const REMEDY_EXEMPTION: &str = "`.one_consumer(<reason>)` on a `RANK` row in \
    crates/guards/src/graph.rs signs for a crate with exactly one shipped consumer. On a crate \
    that is gone, or no longer has exactly one, it permits nothing: delete it.";

/// Every violation of the crate graph and of manifest hygiene, and every
/// unsigned single-consumer crate.
pub fn check(root: &Path) -> Vec<Finding> {
    let mut findings = check_against(root, APP_DEPENDENCY_CEILING);
    findings.extend(unsigned_consumers(root, RANK));
    findings.extend(plugin_folders::check(root));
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
/// Read through [`manifest`], so spacing, a sub-table, a rename or an edge inherited from the
/// workspace cannot hide one, and every rule here reads the same edges.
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

/// Every crate [`allowed_consumers`] restricts is linked, in any table, only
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

/// Every [`Kind::DevOnly`] crate is linked from a dev table alone.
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
        .filter(|dependency| row(dependency).is_some_and(|row| row.kind == DevOnly))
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

/// Every [`Crate::test_features`] feature is turned on from a dev table alone:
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
                if row(krate).is_some_and(|row| row.test_features.contains(&feature.as_str())) {
                    found(&manifest.name, krate, feature, "from a dependency table");
                }
            }
        }
        for (name, value) in manifest::entries_in(&manifest.text, |header| header == "[features]") {
            for listed in value.split('"').skip(1).step_by(2) {
                for row in RANK {
                    let krate = row.name;
                    let own = manifest.name == krate && name == "default";
                    let named = listed.split_once('/').and_then(|(dependency, feature)| {
                        names_crate(manifest, dependency.trim_end_matches('?'), krate)
                            .then_some(feature)
                    });
                    let feature = if own { Some(listed) } else { named };
                    if let Some(feature) = feature.filter(|f| row.test_features.contains(f)) {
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
                if !manifests.iter().any(|m| m.name == dependency)
                    && !plugin_folders::may_link(&manifest.name, &dependency)
                {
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

/// A crate without a rank is simply unguarded by the checks above, which looks green. This is the
/// reminder.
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

/// [`TOP_OF_THE_GRAPH`]'s layer ships with no more sibling crates than its
/// ceiling allows.
fn the_top_stays_under_its_ceiling(manifests: &[Manifest], ceiling: usize) -> Vec<Finding> {
    if !manifests.iter().any(|m| m.name == TOP_OF_THE_GRAPH) {
        return Vec::new();
    }
    let shipped = links_outside_the_layer(manifests, &shell_layer()).len();
    if shipped <= ceiling {
        return Vec::new();
    }
    let line = format!(
        "crates/{TOP_OF_THE_GRAPH}/Cargo.toml: ships with {shipped} sibling crates, over the \
         ceiling of {ceiling} — {RULE_APP_CEILING}"
    );
    vec![Finding::new(line, REMEDY_CEILING_OVER)]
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

/// The keys by which a dependency pins its own source, rather than inheriting one: `version`, and
/// the ones that escape the registry entirely.
const SOURCE_PINNING_KEYS: &[&str] = &["version", "git", "tag", "rev", "branch", "path"];

/// A third-party source is stated in the root manifest and inherited here.
fn versions_live_in_the_root_manifest(manifests: &[Manifest]) -> Vec<Finding> {
    let mut findings = Vec::new();
    for manifest in manifests {
        for dependency in &manifest.dependencies {
            // The `quantick-*` crates depend on each other by path and state no version; the
            // direction checks read those lines. Key and crate both decide, so a key cannot pass a
            // third-party pin off as a sibling. A sibling renamed to another key may state its
            // path, into `crates/`, and nothing else.
            let internal = dependency.package.starts_with("quantick-");
            if internal && dependency.key.starts_with("quantick-") {
                continue;
            }
            let into_crates = dependency
                .sibling
                .as_deref()
                .is_some_and(|sibling| !sibling.starts_with("../"));
            let (name, value) = (&dependency.key, &dependency.value);
            // A bare `foo = "1"`, or an inline table carrying any key that pins a source.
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
/// Read from the manifests rather than from [`RANK`], which says what a crate *may* reach, not what
/// it links. Dev and build dependencies are not consumers (`Dependency::is_production`), and a
/// crate never consumes itself.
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

/// Every crate with exactly one shipped consumer, with that consumer, sorted. [`crate::report`]
/// prints it row by row.
pub fn single_consumers(root: &Path) -> Vec<(String, String)> {
    consumers(root)
        .into_iter()
        .filter_map(|(krate, by)| match by.as_slice() {
            [only] => Some((krate, only.clone())),
            _ => None,
        })
        .collect()
}

/// Every single-consumer crate `rows` does not sign for, and every signature that permits nothing.
fn unsigned_consumers(root: &Path, rows: &[Crate]) -> Vec<Finding> {
    let signed: Vec<&str> = rows
        .iter()
        .filter(|row| row.one_consumer.is_some())
        .map(|row| row.name)
        .collect();
    let consumers = consumers(root);
    let mut findings = Vec::new();
    for (krate, by) in &consumers {
        if let [only] = by.as_slice()
            && !signed.contains(&krate.as_str())
        {
            findings.push(Finding::new(
                format!("  crates/{krate}: its only consumer is `{only}`, and it is not exempt"),
                REMEDY_SINGLE_CONSUMER,
            ));
        }
    }
    for name in signed {
        let stale = match consumers.iter().find(|(krate, _)| krate == name) {
            None => "is not a crate under crates/".to_owned(),
            Some((_, by)) if by.len() != 1 => format!("has {} consumers", by.len()),
            Some(_) => continue,
        };
        findings.push(Finding::new(
            format!("  RANK: {name} {stale} — delete its `one_consumer`"),
            REMEDY_EXEMPTION,
        ));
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
