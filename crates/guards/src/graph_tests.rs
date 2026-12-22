use super::*;
use crate::lines;
use crate::manifest::features_listed;
use crate::scratch_dir::ScratchDir;

/// A manifest body that satisfies everything this guard checks except the
/// dependencies a caller adds.
fn manifest(dependencies: &str) -> String {
    format!(
        "[package]\nname = \"x\"\n\n[dependencies]\n{dependencies}\n[lints]\nworkspace = true\n"
    )
}

/// Build a scratch workspace: one manifest per named crate, and a
/// `CLAUDE.md` naming each of them.
fn workspace(test: &str, crates: &[(&str, &str)]) -> ScratchDir {
    let root = ScratchDir::new(test);
    let mut doc = String::from("# fixture\n\n");
    for (name, dependencies) in crates {
        let dir = root.join(format!("crates/{name}"));
        fs::create_dir_all(&dir).expect("scratch dirs are creatable");
        fs::write(dir.join("Cargo.toml"), manifest(dependencies))
            .expect("the manifest is writable");
        doc.push_str(&format!("- `{name}`\n"));
    }
    fs::write(root.join("CLAUDE.md"), doc).expect("CLAUDE.md is writable");
    root
}

/// Check a fixture workspace against the repository's ranks and the
/// `ui-egui` ceiling the test states.
fn check_fixture(root: &Path, app_ceiling: usize) -> Vec<Finding> {
    check_against(root, app_ceiling)
}

/// A dependency line of the shape every `quantick-*` crate uses.
fn edge(name: &str) -> String {
    format!("quantick-{name} = {{ path = \"../{name}\" }}\n")
}

#[test]
fn a_workspace_that_obeys_every_rule_is_clean() {
    let root = workspace(
        "graph-clean",
        &[
            ("engine", ""),
            ("indicators", &edge("engine")),
            ("pine", &edge("indicators")),
            ("ui-egui", &edge("pine")),
        ],
    );
    assert_eq!(check_fixture(root.path(), 1), Vec::new());
}

#[test]
fn a_reverse_edge_is_a_finding_that_names_the_rule() {
    let root = workspace(
        "graph-reverse",
        &[
            ("engine", &edge("pine")),
            ("indicators", &edge("engine")),
            ("pine", &edge("indicators")),
            ("ui-egui", ""),
        ],
    );
    let findings = check_fixture(root.path(), 0);
    assert_eq!(
        findings.len(),
        1,
        "exactly one edge reverses: {findings:#?}"
    );
    assert!(
        findings[0]
            .line
            .starts_with("crates/engine/Cargo.toml: depends on `pine`"),
        "the finding names the manifest and the edge: {}",
        findings[0].line
    );
    assert!(
        findings[0].line.ends_with(RULE_DIRECTION),
        "the finding names the rule it enforces: {}",
        findings[0].line
    );
}

#[test]
fn a_dev_only_crate_is_refused_outside_a_dev_table() {
    let dev = format!("\n[dev-dependencies]\n{}", edge("test-support"));
    let build = format!("\n[build-dependencies]\n{}", edge("test-support"));
    let root = workspace(
        "graph-dev-only",
        &[
            ("test-support", ""),
            ("engine", &dev),
            ("orderbook", &build),
            ("indicators", &edge("test-support")),
            ("ui-egui", ""),
        ],
    );
    let findings = dev_only_crates_stay_in_dev_tables(&crate_manifests(root.path()));
    let lines: Vec<&str> = findings.iter().map(|f| f.line.as_str()).collect();
    assert_eq!(
        lines.len(),
        2,
        "the plain and the build edge, not the dev one: {lines:#?}"
    );
    assert!(
        lines.iter().any(|l| l.starts_with("crates/indicators/"))
            && lines.iter().any(|l| l.starts_with("crates/orderbook/")),
        "each offending manifest is named: {lines:#?}"
    );
    assert!(
        lines.iter().all(|l| l.ends_with(RULE_DEV_ONLY)),
        "each finding names the rule it enforces: {lines:#?}"
    );
}

#[test]
fn a_feed_may_not_reach_past_the_domain_or_another_feed() {
    let root = workspace(
        "graph-feeds",
        &[
            ("engine", ""),
            ("orderbook", ""),
            ("indicators", &edge("engine")),
            ("pine", &edge("indicators")),
            (
                "feed-binance",
                &format!("{}{}", edge("engine"), edge("orderbook")),
            ),
            (
                "feed-mt5",
                &format!("{}{}", edge("pine"), edge("feed-binance")),
            ),
            ("ui-egui", ""),
        ],
    );
    let findings = feeds_reach_the_domain_only(&crate_manifests(root.path()));
    let lines: Vec<&str> = findings.iter().map(|f| f.line.as_str()).collect();
    assert_eq!(
        lines.len(),
        2,
        "the venue that reaches the script language and the sibling feed: {lines:#?}"
    );
    assert!(
        lines
            .iter()
            .all(|line| line.starts_with("crates/feed-mt5/")),
        "both findings are the one offending venue: {lines:#?}"
    );
    assert!(
        lines.iter().any(|line| line.contains("`pine`"))
            && lines.iter().any(|line| line.contains("`feed-binance`")),
        "each forbidden edge is named: {lines:#?}"
    );
}

#[test]
fn a_crate_with_no_rule_is_reported_rather_than_left_unguarded() {
    let root = workspace(
        "graph-uncovered",
        &[("engine", ""), ("ui-egui", ""), ("newcomer", "")],
    );
    let findings = check_fixture(root.path(), 0);
    assert_eq!(findings.len(), 1, "one crate has no rank: {findings:#?}");
    assert!(
        findings[0].line.contains("crates/newcomer/Cargo.toml")
            && findings[0].line.contains("no rank covers this crate"),
        "the finding names the unguarded crate: {}",
        findings[0].line
    );
}

#[test]
fn a_crate_absent_from_the_architecture_list_is_a_finding() {
    let root = workspace("graph-unlisted", &[("engine", ""), ("ui-egui", "")]);
    fs::write(root.join("CLAUDE.md"), "# fixture\n\n- `ui-egui`\n").expect("CLAUDE.md is writable");
    let findings = check_fixture(root.path(), 0);
    assert_eq!(findings.len(), 1, "one crate is unnamed: {findings:#?}");
    assert!(
        findings[0].line.contains("does not name `engine`")
            && findings[0].line.ends_with(RULE_CRATE_LIST),
        "the finding names the crate and the rule: {}",
        findings[0].line
    );
}

#[test]
fn a_family_glob_covers_only_the_crates_its_prefix_names() {
    for (name, krate, covered) in [
        ("control-*", "control-wire", true),
        ("control-*", "control", false),
        ("control-*", "controls", false),
        ("control", "control", true),
        ("*", "engine", false),
        ("feed*", "feed-mt5", false),
    ] {
        assert_eq!(covers(name, krate), covered, "`{name}` covering `{krate}`");
    }
}

#[test]
fn a_third_party_version_outside_the_root_manifest_is_a_finding() {
    let root = workspace(
        "graph-versions",
        &[
            (
                "engine",
                "serde = { workspace = true }\nrust_decimal=\"1\"\n",
            ),
            ("ui-egui", ""),
        ],
    );
    let findings = check_fixture(root.path(), 0);
    assert_eq!(
        findings.len(),
        1,
        "only the pinned entry offends: {findings:#?}"
    );
    assert!(
        findings[0].line.contains("rust_decimal")
            && findings[0].line.ends_with(RULE_WORKSPACE_DEPENDENCIES),
        "the finding names the entry and the rule: {}",
        findings[0].line
    );
}

/// An inline table written across lines hid everything below its first
/// line from an earlier version of this rule. The pin is on the second.
#[test]
fn a_multi_line_inline_table_cannot_hide_its_pin() {
    let root = workspace(
        "graph-multiline",
        &[
            (
                "engine",
                "tokio = {\n    features = [\"rt\"],\n    version = \"1\",\n}\n",
            ),
            ("ui-egui", ""),
        ],
    );
    let findings = check_fixture(root.path(), 0);
    assert_eq!(findings.len(), 1, "the pin is found: {findings:#?}");
    assert!(
        findings[0].line.contains("tokio"),
        "the finding names the dependency: {}",
        findings[0].line
    );
}

/// The spelling that would have walked past the old line scan: no spaces
/// around the `=`, which this workspace already writes for versions.
#[test]
fn a_reverse_edge_written_without_spaces_is_still_a_finding() {
    let root = workspace(
        "graph-tight-spelling",
        &[
            (
                "engine",
                "quantick-pine={path=\"../pine\"}
",
            ),
            ("indicators", &edge("engine")),
            ("pine", &edge("indicators")),
            ("ui-egui", ""),
        ],
    );
    let findings = check_fixture(root.path(), 0);
    assert_eq!(
        findings.len(),
        1,
        "the tight spelling is read: {findings:#?}"
    );
    assert!(
        findings[0]
            .line
            .starts_with("crates/engine/Cargo.toml: depends on `pine`"),
        "the finding names the edge: {}",
        findings[0].line
    );
}

/// An edge in an inline table spread over several lines is one edge, and
/// the shared parser is what makes it visible here as it is to the
/// version rule.
#[test]
fn a_multi_line_path_dependency_is_still_an_edge() {
    let root = workspace(
        "graph-multiline-edge",
        &[
            (
                "engine",
                "quantick-pine = {
    path = \"../pine\",
    optional = true,
}
",
            ),
            ("ui-egui", ""),
        ],
    );
    let findings = check_fixture(root.path(), 0);
    assert!(
        findings
            .iter()
            .any(|f| f.line.contains("depends on `pine`")),
        "the edge is seen across the line break: {findings:#?}"
    );
}

#[test]
fn a_crate_that_does_not_inherit_the_lints_is_a_finding() {
    let root = workspace("graph-lints", &[("engine", ""), ("ui-egui", "")]);
    fs::write(
        root.join("crates/engine/Cargo.toml"),
        "[package]\nname = \"x\"\n\n[dependencies]\n",
    )
    .expect("the manifest is writable");
    let findings = check_fixture(root.path(), 0);
    assert_eq!(findings.len(), 1, "one crate opts out: {findings:#?}");
    assert!(
        findings[0]
            .line
            .contains("does not inherit the workspace lints")
            && findings[0].line.ends_with(RULE_WORKSPACE_LINTS),
        "the finding names the rule: {}",
        findings[0].line
    );
}

/// The repository this crate ships in obeys its own graph. The check that
/// would have failed on the `feed-* → pine` edge the prose once claimed.
#[test]
fn this_workspace_obeys_the_graph() {
    assert_eq!(check(&crate::workspace_root()), Vec::new());
}

#[test]
fn the_hook_reads_manifests_and_the_architecture_list_and_nothing_else() {
    assert!(in_scope("crates/engine/Cargo.toml"));
    assert!(in_scope("CLAUDE.md"));
    assert!(in_scope("Cargo.toml"));
    assert!(in_scope(EXEMPTIONS_FILE));
    assert!(!in_scope("crates/engine/src/lib.rs"));
    assert!(!in_scope("AGENTS.md"));
}

/// A sideways edge is refused as firmly as an upward one: two crates of
/// one rank could otherwise reach each other.
#[test]
fn an_edge_to_a_crate_of_the_same_rank_is_a_finding() {
    let root = workspace(
        "graph-same-rank",
        &[
            ("engine", ""),
            ("indicators", &edge("engine")),
            ("pine", &edge("indicators")),
            ("sim", &edge("pine")),
            ("ui-egui", ""),
        ],
    );
    let findings = check_fixture(root.path(), 0);
    assert_eq!(findings.len(), 1, "the sideways edge: {findings:#?}");
    assert!(
        findings[0]
            .line
            .starts_with("crates/sim/Cargo.toml: depends on `pine` (rank 2)")
            && findings[0].line.contains("its own rank 2"),
        "the finding names both ranks: {}",
        findings[0].line
    );
}

/// A test links what it names, so a dev edge counts like a shipped one.
#[test]
fn an_upward_dev_dependency_is_a_finding() {
    let root = workspace(
        "graph-dev-upward",
        &[
            ("engine", &format!("\n[dev-dependencies]\n{}", edge("pine"))),
            ("indicators", &edge("engine")),
            ("pine", &edge("indicators")),
            ("ui-egui", ""),
        ],
    );
    let findings = check_fixture(root.path(), 0);
    assert_eq!(findings.len(), 1, "the dev edge: {findings:#?}");
    assert!(
        findings[0]
            .line
            .starts_with("crates/engine/Cargo.toml: depends on `pine`"),
        "the finding names the dev edge: {}",
        findings[0].line
    );
}

/// `ui-egui`'s cap counts shipped, non-optional sibling entries once each:
/// a dev entry, an optional one and a crate named twice add nothing.
#[test]
fn the_app_ceiling_fails_above_and_asks_to_shrink_below() {
    let app = format!(
        "{}{}quantick-sim = {{ path = \"../sim\", optional = true }}\n\
             [dev-dependencies]\n{}{}",
        edge("engine"),
        edge("pine"),
        edge("pine"),
        edge("indicators"),
    );
    let root = workspace(
        "graph-ceiling",
        &[
            ("engine", ""),
            ("indicators", &edge("engine")),
            ("pine", &edge("indicators")),
            ("sim", ""),
            ("ui-egui", &app),
        ],
    );
    assert_eq!(check_fixture(root.path(), 2), Vec::new());
    let over = check_fixture(root.path(), 1);
    assert!(
        over.len() == 1
            && over[0]
                .line
                .contains("ships with 2 sibling crates, over the ceiling of 1"),
        "one over the cap: {over:#?}"
    );
    let under = check_fixture(root.path(), 3);
    assert!(
        under.len() == 1
            && under[0]
                .line
                .contains("under the ceiling of 3: lower `APP_DEPENDENCY_CEILING` to 2")
            && under[0].line.ends_with(RULE_APP_CEILING),
        "one under the cap asks for the lower number: {under:#?}"
    );
}

/// Shrink-only, pinned: a higher ceiling has to edit this test, which a
/// review sees. 23 after `ui-egui` dropped `quantick-indicators` and
/// `quantick-trading`; 24 when `shell-runtime` linked `quantick-script-js`,
/// signed as an architecture move: the JavaScript engine is C, so the shell
/// layer is the only place it may be linked (ADR 0005).
#[test]
fn the_ceiling_only_shrinks() {
    const { assert!(APP_DEPENDENCY_CEILING <= 24, "the app ceiling only falls") };
}

/// Moving wiring from `ui-egui` into a shell-layer crate costs no link: the
/// edge between the two is not counted, and a sibling both link counts
/// once.
#[test]
fn the_ceiling_counts_the_shell_layer_once() {
    let runtime = format!("{}{}", edge("feed"), edge("engine"));
    let app = format!("{}{}", edge("shell-runtime"), edge("engine"));
    let root = workspace(
        "graph-shell-layer",
        &[
            ("engine", ""),
            ("feed", &edge("engine")),
            ("shell-runtime", &runtime),
            ("ui-egui", &app),
        ],
    );
    let manifests = crate_manifests(root.path());
    let alone: Vec<String> = links_outside_the_layer(&manifests, &["ui-egui"])
        .into_iter()
        .collect();
    assert_eq!(
        alone,
        ["engine", "shell-runtime"],
        "a layer of `ui-egui` alone would count the runtime"
    );
    assert_eq!(SHELL_LAYER, ["ui-egui", "shell-runtime"]);
    let both: Vec<String> = links_outside_the_layer(&manifests, SHELL_LAYER)
        .into_iter()
        .collect();
    assert_eq!(both, ["engine", "feed"], "the layer counts as one crate");
}

/// The shell's runtime sits in the shell layer, below the window and above
/// everything it links, and may link `feed` and `platform` as the window does.
#[test]
fn the_shell_runtime_is_ranked_below_the_window_and_may_link_the_exceptions() {
    assert!(rank_of("shell-runtime") < rank_of("ui-egui"));
    assert!(rank_of("shell-runtime") > rank_of("ui-model"));
    assert!(rank_of("shell-runtime") > rank_of("gateway"));
    for exception in ["feed", "gateway", "platform"] {
        assert!(
            allowed_consumers(exception).is_some_and(|by| by.contains(&"shell-runtime")),
            "`{exception}`"
        );
    }
}

/// A test-only feature of the shell's runtime turned on outside a dev table
/// is a finding wherever it is spelled: a plain or build dependency entry,
/// another crate's `[features]` table, or the runtime's own `default`. The
/// dev table may name it.
#[test]
fn a_test_only_feature_outside_a_dev_table_is_a_finding() {
    let runtime =
        "quantick-shell-runtime = { path = \"../shell-runtime\", features = [\"test-support\"] }\n";
    let root = workspace(
        "graph-dev-only-features",
        &[
            ("engine", ""),
            (
                "shell-runtime",
                &format!(
                    "{}\n[features]\ndefault = [\"test-support\"]\ntest-support = []\n",
                    edge("engine")
                ),
            ),
            ("ui-model", runtime),
            (
                "ui-egui",
                &format!(
                    "{}\n[features]\nharness = [\"quantick-shell-runtime/test-support\"]\n\
                     \n[build-dependencies]\n{runtime}\n[dev-dependencies]\n{runtime}",
                    edge("shell-runtime")
                ),
            ),
        ],
    );
    let findings: Vec<Finding> =
        dev_only_features_stay_in_dev_tables(&crate_manifests(root.path()));
    let lines: Vec<&str> = findings.iter().map(|f| f.line.as_str()).collect();
    assert_eq!(lines.len(), 4, "{lines:#?}");
    assert!(
        lines[0].starts_with("crates/shell-runtime/Cargo.toml: turns on `shell-runtime`'s test-only feature `test-support` from a `[features]` table")
            && lines[1].starts_with("crates/ui-egui/Cargo.toml: turns on `shell-runtime`'s test-only feature `test-support` from a dependency table")
            && lines[2].starts_with("crates/ui-egui/Cargo.toml: turns on `shell-runtime`'s test-only feature `test-support` from a `[features]` table")
            && lines[3].starts_with("crates/ui-model/Cargo.toml: turns on `shell-runtime`'s test-only feature `test-support` from a dependency table")
            && findings.iter().all(|f| f.line.ends_with(RULE_DEV_ONLY_FEATURES)
                && f.remedy == REMEDY_DEV_ONLY_FEATURES),
        "{lines:#?}"
    );
}

/// The feature list is read wherever the value spells it.
#[test]
fn a_feature_list_is_read_however_it_is_spaced() {
    assert_eq!(
        features_listed("{ path = \"../x\", features=[\"a\",\"b\"] }"),
        ["a", "b"]
    );
    assert_eq!(features_listed("{ path = \"../x\" }"), Vec::<&str>::new());
}

#[test]
fn no_crate_is_ranked_twice() {
    let mut names: Vec<&str> = RANK.iter().map(|(name, _)| *name).collect();
    names.sort_unstable();
    let ranked = names.len();
    names.dedup();
    assert_eq!(names.len(), ranked, "no crate is ranked twice");
}

/// The numbers [`crate::report`] prints, on a fixture: a crate named in
/// two tables is one edge, and the depth is the longest chain.
#[test]
fn the_report_counts_each_edge_once_and_the_longest_chain() {
    let root = workspace(
        "graph-report",
        &[
            ("engine", ""),
            ("indicators", &edge("engine")),
            ("pine", &edge("indicators")),
            (
                "ui-egui",
                &format!("{}\n[dev-dependencies]\n{}", edge("pine"), edge("pine")),
            ),
        ],
    );
    assert_eq!(edges(root.path()), 3);
    assert_eq!(max_depth(root.path()), 3);
}

/// A cycle, which the direction check reports, ends the depth walk
/// rather than recursing forever.
#[test]
fn the_depth_walk_survives_a_cycle() {
    let root = workspace(
        "graph-cycle",
        &[
            ("engine", &edge("indicators")),
            ("indicators", &edge("engine")),
            ("pine", &edge("indicators")),
        ],
    );
    assert_eq!(max_depth(root.path()), 2);
}

/// A lower rank is not enough: a leaf links to nothing above it, and the
/// broker venue is the feed host's and the window's alone.
#[test]
fn a_restricted_crate_linked_by_another_is_a_finding() {
    let root = workspace(
        "graph-consumers",
        &[
            ("mcp", ""),
            ("broker-mt5", ""),
            ("chart", &edge("mcp")),
            ("paper", &edge("broker-mt5")),
            ("feed", &edge("broker-mt5")),
            ("ui-egui", ""),
        ],
    );
    let findings = check_fixture(root.path(), 0);
    let lines: Vec<&str> = findings.iter().map(|f| f.line.as_str()).collect();
    assert_eq!(
        lines.len(),
        2,
        "chart and paper offend, feed does not: {lines:#?}"
    );
    assert!(
        lines[0].starts_with("crates/chart/Cargo.toml: depends on `mcp`, which no crate may link")
            && lines[1].starts_with(
                "crates/paper/Cargo.toml: depends on `broker-mt5`, which only `ui-egui`, `feed` may link"
            )
            && lines.iter().all(|line| line.ends_with(RULE_CONSUMERS)),
        "each names the edge and the rule: {lines:#?}"
    );
}

/// A crate outside the Pine allowlist that links `pine` is a finding, and so
/// is an allowlisted crate that no longer links it: the list only shrinks.
#[test]
fn the_pine_allowlist_refuses_new_consumers_and_stale_entries() {
    let root = workspace(
        "graph-pine",
        &[
            ("pine", ""),
            ("chart", &edge("pine")),
            ("control-wire", ""),
            ("strategy", &edge("pine")),
            ("backtest", &edge("pine")),
        ],
    );
    let findings = only_the_allowlist_links_pine(&crate_manifests(root.path()));
    let lines: Vec<&str> = findings.iter().map(|f| f.line.as_str()).collect();
    assert_eq!(
        lines.len(),
        3,
        "backtest, control-wire and strategy offend: {lines:#?}"
    );
    let pine = "depends on `pine`, which only `chart`, `control-wire` may link";
    assert!(
        lines[0].starts_with(&format!("crates/backtest/Cargo.toml: {pine}"))
            && lines[1].starts_with(&format!("crates/strategy/Cargo.toml: {pine}"))
            && lines[2].starts_with(
                "crates/control-wire/Cargo.toml: listed in `PINE_CONSUMERS` but no longer links `pine`"
            )
            && lines.iter().all(|line| line.ends_with(RULE_PINE))
            && findings.iter().all(|f| f.remedy == REMEDY_PINE),
        "each names the crate and the ADR: {lines:#?}"
    );
}

/// A path that leads out of `crates/` has no rank to compare and is
/// reported rather than passing unread.
#[test]
fn a_path_dependency_outside_the_workspace_crates_is_a_finding() {
    let root = workspace(
        "graph-outside",
        &[
            ("engine", "vendored = { path = \"../../vendor/x\" }\n"),
            ("ui-egui", ""),
        ],
    );
    let findings = check_fixture(root.path(), 0);
    assert!(
        findings.iter().any(|f| f
            .line
            .contains("depends by path on `../vendor/x`, which is no ranked crate")),
        "the stray path is named: {findings:#?}"
    );
}

// --- Single-consumer crates, signed for ---------------------------------------

/// [`workspace`] with the exemption file beside it.
fn signed_workspace(crates: &[(&str, String)], exemptions: &str) -> ScratchDir {
    let crates: Vec<(&str, &str)> = crates.iter().map(|(n, body)| (*n, body.as_str())).collect();
    let root = workspace("single-consumer", &crates);
    fs::create_dir_all(root.join("crates/guards")).expect("guards dir is creatable");
    crate::guard_manifest::write_section(
        root.path(),
        EXEMPTIONS_FILE,
        EXEMPTIONS_SECTION,
        exemptions,
    )
    .expect("exemptions are writable");
    root
}

fn uses(names: &[&str]) -> String {
    names.iter().map(|name| edge(name)).collect()
}

/// `engine` has two consumers; `feed` has one; `ui-egui` and `backtest` are
/// leaves with none.
fn consumer_graph() -> Vec<(&'static str, String)> {
    vec![
        ("ui-egui", uses(&["engine", "feed"])),
        ("backtest", uses(&["engine"])),
        ("engine", String::new()),
        ("feed", uses(&["engine"])),
    ]
}

#[test]
fn a_crate_with_one_consumer_and_no_exemption_fails() {
    let crates = consumer_graph();
    let root = signed_workspace(&crates, "");
    let found = lines(&unsigned_consumers(root.path()));
    assert_eq!(
        found, "  crates/feed: its only consumer is `ui-egui`, and it is not exempt",
        "leaves and multi-consumer crates are not findings"
    );
    assert_eq!(
        single_consumers(root.path()),
        vec![("feed".to_owned(), "ui-egui".to_owned())]
    );
}

/// How exemptions and dependency tables decide, one row per case: what the
/// `backtest` manifest adds, the exemption file, and every line that must be
/// reported — none for a clean row. A dev-dependency cannot buy the second
/// consumer; a target-specific one is shipped and can.
#[test]
fn exemptions_and_consumer_tables_decide_as_signed() {
    let feed = edge("feed");
    let dev = format!("\n[dev-dependencies]\n{feed}");
    let target = format!("\n[target.'cfg(windows)'.dependencies]\n{feed}");
    let only = "crates/feed: its only consumer is `ui-egui`";
    let rows: [(&str, &str, &str, &[&str]); 7] = [
        ("signed exemption", "", "# note\nfeed the venue host\n", &[]),
        (
            "no reason",
            "",
            "feed\n",
            &[":2: exempts feed with no reason", only],
        ),
        (
            "duplicate",
            "",
            "feed a\nfeed b\n",
            &["already exempt on line 2"],
        ),
        (
            "gained a consumer",
            &feed,
            "feed the venue host\n",
            &["feed has 2 consumers — delete the line"],
        ),
        (
            "missing crate",
            "",
            "feed a\ngone b\n",
            &["gone is not a crate under crates/"],
        ),
        ("dev-dependency", &dev, "", &[only]),
        ("target-specific dependency", &target, "", &[]),
    ];
    for (name, extra, exemptions, expected) in rows {
        let mut crates = consumer_graph();
        crates[1].1.push_str(extra);
        let found = lines(&unsigned_consumers(
            signed_workspace(&crates, exemptions).path(),
        ));
        assert_eq!(found.is_empty(), expected.is_empty(), "{name}: {found}");
        for line in expected {
            assert!(found.contains(line), "{name}: {found}");
        }
    }
}

#[test]
fn manifests_and_the_exemptions_are_in_scope_at_edit_time() {
    let crates = consumer_graph();
    let root = signed_workspace(&crates, "");
    assert!(!check_file(root.path(), "crates/ui-egui/Cargo.toml").is_empty());
    let found = lines(&check_file(root.path(), EXEMPTIONS_FILE));
    assert!(
        found.contains("crates/feed: its only consumer is `ui-egui`"),
        "the registered graph guard reports it: {found}"
    );
    assert!(check_file(root.path(), "crates/ui-egui/src/lib.rs").is_empty());
}

// --- Every manifest shape, through the one parser ------------------------------

/// The engine's edge to `pine` in every shape cargo accepts: the plain entry
/// first, then a sub-table, a rename, dotted keys, and inheritance from the
/// root manifest by name and through its table, headers spaced around their
/// dots, and a trailing comment that only mentions inheritance. `root` is the
/// root manifest the shape needs, if any.
fn edge_shapes() -> [(&'static str, &'static str, &'static str); 9] {
    [
        ("plain", "quantick-pine = { path = \"../pine\" }\n", ""),
        (
            "sub-table",
            "[dependencies.quantick-pine]\npath = \"../pine\"\n",
            "",
        ),
        (
            "rename",
            "language = { package = \"quantick-pine\", path = \"../pine\" }\n",
            "",
        ),
        ("dotted keys", "quantick-pine.path = \"../pine\"\n", ""),
        (
            "inherited by name",
            "quantick-pine = { workspace = true }\n",
            "",
        ),
        (
            "inherited through the root table",
            "language = { workspace = true }\n",
            "[workspace.dependencies]\n\
             language = { package = \"quantick-pine\", path = \"crates/pine\" }\n",
        ),
        (
            "spaced-dot target table",
            "\n[target.'cfg(windows)' . dependencies]\nquantick-pine = { path = \"../pine\" }\n",
            "",
        ),
        (
            "spaced-dot sub-table",
            "[dependencies . quantick-pine]\npath = \"../pine\"\n",
            "",
        ),
        (
            "trailing comment",
            "lang = { package = \"quantick-pine\", path = \"../pine\" } # not workspace = true\n",
            "",
        ),
    ]
}

/// [`workspace`] with the root manifest `root` beside it, when there is one.
fn workspace_with_root(test: &str, root_manifest: &str, crates: &[(&str, &str)]) -> ScratchDir {
    let root = workspace(test, crates);
    if !root_manifest.is_empty() {
        fs::write(root.join("Cargo.toml"), root_manifest).expect("the root manifest is writable");
    }
    root
}

/// A reverse edge is the same one finding in every shape, and the report
/// counts it as the same one edge. The old parser saw only the plain entry.
#[test]
fn a_reverse_edge_is_a_finding_in_every_manifest_shape() {
    for (shape, engine, root_manifest) in edge_shapes() {
        let root = workspace_with_root(
            "graph-edge-shapes",
            root_manifest,
            &[
                ("engine", engine),
                ("indicators", &edge("engine")),
                ("pine", &edge("indicators")),
                ("ui-egui", ""),
            ],
        );
        let findings = check_fixture(root.path(), 0);
        assert_eq!(findings.len(), 1, "{shape}: {findings:#?}");
        assert!(
            findings[0]
                .line
                .starts_with("crates/engine/Cargo.toml: depends on `pine` (rank 2)")
                && findings[0].line.ends_with(RULE_DIRECTION),
            "{shape}: {}",
            findings[0].line
        );
        assert_eq!(edges(root.path()), 3, "{shape}: the edge is counted once");
    }
}

/// `test-support` in a shipped table is a finding in every shape, and the
/// same shape under a dev table, a target's included, is clean.
#[test]
fn a_dev_only_crate_is_refused_outside_a_dev_table_in_every_manifest_shape() {
    let shapes = [
        ("plain", "", edge("test-support")),
        (
            "target sub-table",
            "",
            "[target.'cfg(windows)'.dependencies.quantick-test-support]\npath = \"../test-support\"\n"
                .to_owned(),
        ),
        (
            "rename",
            "",
            "fixtures = { package = \"quantick-test-support\", path = \"../test-support\" }\n"
                .to_owned(),
        ),
        (
            "inherited",
            "[workspace.dependencies]\nquantick-test-support = { path = \"crates/test-support\" }\n",
            "quantick-test-support = { workspace = true }\n".to_owned(),
        ),
    ];
    for (shape, root_manifest, shipped) in shapes {
        let dev = shipped.replace(
            "[target.'cfg(windows)'.dependencies.",
            "[target.'cfg(windows)'.dev-dependencies.",
        );
        let dev = if dev.starts_with('[') {
            dev
        } else {
            format!("\n[dev-dependencies]\n{dev}")
        };
        let root = workspace_with_root(
            "graph-dev-only-shapes",
            root_manifest,
            &[
                ("test-support", ""),
                ("indicators", &shipped),
                ("engine", &dev),
                ("ui-egui", ""),
            ],
        );
        let findings = dev_only_crates_stay_in_dev_tables(&crate_manifests(root.path()));
        let lines: Vec<&str> = findings.iter().map(|f| f.line.as_str()).collect();
        assert_eq!(
            lines.len(),
            1,
            "{shape}: only the shipped entry: {lines:#?}"
        );
        assert!(
            lines[0].starts_with("crates/indicators/Cargo.toml: names `test-support`"),
            "{shape}: {lines:#?}"
        );
    }
}

/// The shell runtime's test-only feature, turned on from a shipped table, is
/// a finding in every shape: inherited with the feature on the member or on
/// the root's entry, in a sub-table, and through a renamed key in
/// `[features]`. The same entries under `[dev-dependencies]` are clean.
#[test]
fn a_test_only_feature_is_a_finding_in_every_manifest_shape() {
    let root_runtime = "[workspace.dependencies]\n\
        quantick-shell-runtime = { path = \"crates/shell-runtime\" }\n\
        rt-tested = { package = \"quantick-shell-runtime\", path = \"crates/shell-runtime\", \
        features = [\"test-support\"] }\n";
    let shapes = [
        (
            "plain",
            "quantick-shell-runtime = { path = \"../shell-runtime\", features = [\"test-support\"] }\n",
        ),
        (
            "inherited, the member's feature",
            "quantick-shell-runtime = { workspace = true, features = [\"test-support\"] }\n",
        ),
        (
            "inherited, the root's feature",
            "rt-tested = { workspace = true }\n",
        ),
        (
            "sub-table",
            "[dependencies.quantick-shell-runtime]\npath = \"../shell-runtime\"\n\
             features = [\"test-support\"]\n",
        ),
        (
            "renamed key in [features]",
            "rt = { package = \"quantick-shell-runtime\", path = \"../shell-runtime\", optional = true }\n\
             \n[features]\nharness = [\"rt?/test-support\"]\n",
        ),
    ];
    for (shape, shipped) in shapes {
        let dev = shipped.replace("[features]", "[unrelated]").replace(
            "[dependencies.quantick-shell-runtime]",
            "[dev-dependencies.quantick-shell-runtime]",
        );
        let dev = if dev.starts_with('[') {
            dev
        } else {
            format!("\n[dev-dependencies]\n{dev}")
        };
        let root = workspace_with_root(
            "graph-dev-only-feature-shapes",
            root_runtime,
            &[
                ("engine", ""),
                ("shell-runtime", "\n[features]\ntest-support = []\n"),
                ("ui-model", shipped),
                ("ui-egui", &dev),
            ],
        );
        let findings = dev_only_features_stay_in_dev_tables(&crate_manifests(root.path()));
        let lines: Vec<&str> = findings.iter().map(|f| f.line.as_str()).collect();
        assert_eq!(
            lines.len(),
            1,
            "{shape}: only the shipped entry: {lines:#?}"
        );
        assert!(
            lines[0].starts_with(
                "crates/ui-model/Cargo.toml: turns on `shell-runtime`'s test-only feature `test-support`"
            ),
            "{shape}: {lines:#?}"
        );
    }
}

/// A sibling linked through a sub-table, a rename or the root's table is a
/// shipped consumer like a plain entry: `feed` gains its second one.
#[test]
fn a_consumer_counts_in_every_manifest_shape() {
    let shapes = [
        ("plain", "", edge("feed")),
        (
            "sub-table",
            "",
            "[dependencies.quantick-feed]\npath = \"../feed\"\n".to_owned(),
        ),
        (
            "rename",
            "",
            "venues = { package = \"quantick-feed\", path = \"../feed\" }\n".to_owned(),
        ),
        (
            "inherited",
            "[workspace.dependencies]\nquantick-feed = { path = \"crates/feed\" }\n",
            "quantick-feed = { workspace = true }\n".to_owned(),
        ),
    ];
    for (shape, root_manifest, extra) in shapes {
        let mut crates = consumer_graph();
        crates[1].1.push_str(&extra);
        let root = signed_workspace(&crates, "");
        if !root_manifest.is_empty() {
            fs::write(root.join("Cargo.toml"), root_manifest)
                .expect("the root manifest is writable");
        }
        assert_eq!(
            lines(&unsigned_consumers(root.path())),
            "",
            "{shape}: feed has two consumers"
        );
    }
}

/// A source pinned in a sub-table is the pin it is inline; a renamed sibling
/// is a sibling, not a third-party crate pinning a path. Neither the key nor
/// the crate alone exempts a pin: a `quantick-*` key renaming a third-party
/// crate, and a sibling renamed and pinned to a version, are findings.
#[test]
fn a_pin_is_read_in_a_sub_table_and_a_renamed_sibling_is_no_pin() {
    for (shape, engine, pinned) in [
        ("plain", "tokio = { version = \"1\" }\n", true),
        ("sub-table", "[dependencies.tokio]\nversion = \"1\"\n", true),
        ("dotted keys", "tokio.version = \"1\"\n", true),
        (
            "inherited sub-table",
            "[dependencies.tokio]\nworkspace = true\n",
            false,
        ),
        (
            "renamed sibling",
            "book = { package = \"quantick-orderbook\", path = \"../orderbook\" }\n",
            false,
        ),
        (
            "plain sibling",
            "quantick-orderbook = { path = \"../orderbook\" }\n",
            false,
        ),
        (
            "internal key, third-party crate",
            "quantick-x = { package = \"serde\", version = \"1\" }\n",
            true,
        ),
        (
            "renamed sibling pinned to a version",
            "book = { package = \"quantick-orderbook\", version = \"1\" }\n",
            true,
        ),
        (
            "renamed sibling by a path out of crates/",
            "book = { package = \"quantick-orderbook\", path = \"../../vendor/x\" }\n",
            true,
        ),
    ] {
        let root = workspace(
            "graph-pin-shapes",
            &[("orderbook", ""), ("engine", engine), ("ui-egui", "")],
        );
        let findings = versions_live_in_the_root_manifest(&crate_manifests(root.path()));
        assert_eq!(
            findings.len(),
            usize::from(pinned),
            "{shape}: {findings:#?}"
        );
    }
}

/// The guards crate depends on nothing in any table or shape; the empty
/// manifest it ships with is clean.
#[test]
fn the_guards_depend_on_nothing_in_any_manifest_shape() {
    for (shape, guards, found) in [
        ("empty", "", false),
        ("plain", "serde = { workspace = true }\n", true),
        (
            "sub-table",
            "[dev-dependencies.serde]\nworkspace = true\n",
            true,
        ),
        (
            "sibling by rename",
            "e = { package = \"quantick-engine\", path = \"../engine\" }\n",
            true,
        ),
    ] {
        let root = workspace("graph-guards-empty", &[("engine", ""), ("guards", guards)]);
        let findings = the_guards_depend_on_nothing(&crate_manifests(root.path()));
        assert_eq!(!findings.is_empty(), found, "{shape}: {findings:#?}");
        assert!(
            findings
                .iter()
                .all(|f| f.line.ends_with(RULE_GUARDS_DEPEND_ON_NOTHING)),
            "{shape}: {findings:#?}"
        );
    }
}
