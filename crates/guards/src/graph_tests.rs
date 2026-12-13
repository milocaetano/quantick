use super::*;
use crate::lines;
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
/// review sees.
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
        "today's layer is `ui-egui`"
    );
    let both: Vec<String> = links_outside_the_layer(&manifests, &["ui-egui", "shell-runtime"])
        .into_iter()
        .collect();
    assert_eq!(both, ["engine", "feed"], "the layer counts as one crate");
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
    fs::write(root.join(EXEMPTIONS_FILE), exemptions).expect("exemptions are writable");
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

#[test]
fn a_signed_exemption_passes() {
    let crates = consumer_graph();
    let root = signed_workspace(&crates, "# note\nfeed the venue host\n");
    assert!(
        unsigned_consumers(root.path()).is_empty(),
        "{:?}",
        unsigned_consumers(root.path())
    );
}

#[test]
fn an_exemption_without_a_reason_permits_nothing() {
    let crates = consumer_graph();
    let root = signed_workspace(&crates, "feed\n");
    let found = lines(&unsigned_consumers(root.path()));
    assert!(found.contains(":1: exempts feed with no reason"), "{found}");
    assert!(found.contains("crates/feed: its only consumer"), "{found}");
}

#[test]
fn a_duplicate_exemption_is_a_finding() {
    let crates = consumer_graph();
    let root = signed_workspace(&crates, "feed a\nfeed b\n");
    let found = lines(&unsigned_consumers(root.path()));
    assert!(found.contains("already exempt on line 1"), "{found}");
}

/// Teeth the other way: an exemption the graph no longer needs.
#[test]
fn an_exemption_for_a_crate_that_gained_a_consumer_is_stale() {
    let mut crates = consumer_graph();
    crates[1].1 = uses(&["engine", "feed"]);
    let root = signed_workspace(&crates, "feed the venue host\n");
    let found = lines(&unsigned_consumers(root.path()));
    assert!(
        found.contains("feed has 2 consumers — delete the line"),
        "{found}"
    );
}

#[test]
fn an_exemption_for_a_missing_crate_is_stale() {
    let crates = consumer_graph();
    let root = signed_workspace(&crates, "feed a\ngone b\n");
    let found = lines(&unsigned_consumers(root.path()));
    assert!(
        found.contains("gone is not a crate under crates/"),
        "{found}"
    );
}

/// A test linking a crate is not a consumer: the dev-dependency cannot
/// buy the second consumer.
#[test]
fn a_dev_dependency_is_not_a_consumer() {
    let mut crates = consumer_graph();
    crates[1].1 = format!(
        "{}\n[dev-dependencies]\nquantick-feed = {{ path = \"../feed\" }}\n",
        uses(&["engine"])
    );
    let root = signed_workspace(&crates, "");
    let found = lines(&unsigned_consumers(root.path()));
    assert!(
        found.contains("crates/feed: its only consumer is `ui-egui`"),
        "{found}"
    );
}

#[test]
fn a_target_specific_dependency_is_a_consumer() {
    let mut crates = consumer_graph();
    crates[1].1 = format!(
        "{}\n[target.'cfg(windows)'.dependencies]\nquantick-feed = {{ path = \"../feed\" }}\n",
        uses(&["engine"])
    );
    let root = signed_workspace(&crates, "");
    assert!(
        unsigned_consumers(root.path()).is_empty(),
        "{:?}",
        unsigned_consumers(root.path())
    );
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
