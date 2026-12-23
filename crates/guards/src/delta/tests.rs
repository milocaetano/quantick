use super::*;
use crate::app_lines;
use crate::scratch_dir::ScratchDir;

fn tree(lines: usize) -> ScratchDir {
    tree_at(lines, 1000)
}

/// A tree whose app crate measures `lines` against a recorded `ceiling`.
fn tree_at(lines: usize, ceiling: usize) -> ScratchDir {
    let root = ScratchDir::new("delta");
    fs::create_dir_all(root.join("crates/ui-egui/src")).unwrap();
    fs::create_dir_all(root.join("crates/guards")).unwrap();
    fs::write(
        root.join("crates/ui-egui/src/lib.rs"),
        "fn line() {}\n".repeat(lines),
    )
    .unwrap();
    crate::guard_manifest::write_section(
        root.path(),
        app_lines::BASELINE_FILE,
        app_lines::POLICY.section,
        &format!("!budget {ceiling}\ncrates/ui-egui {ceiling}\n"),
    )
    .unwrap();
    root
}

fn guard() -> &'static Guard {
    crate::GUARDS
        .iter()
        .find(|guard| guard.name == "app-lines")
        .unwrap()
}

fn fragment(root: &Path, name: &str, content: &str) {
    let dir = root.join(app_lines::POLICY.raises_dir());
    fs::create_dir_all(&dir).unwrap();
    let prefix = app_lines::POLICY.raise_prefix();
    fs::write(dir.join(format!("{prefix}{name}")), content).unwrap();
}

#[test]
fn delta_branches_require_own_raises() {
    let base = tree(500);
    let first = tree(501);
    let second = tree(502);
    let shrink = tree(10);
    assert!(!check(first.path(), base.path(), guard()).is_empty());
    assert!(!check(second.path(), base.path(), guard()).is_empty());
    assert!(check(shrink.path(), base.path(), guard()).is_empty());
    fragment(
        first.path(),
        "first.txt",
        "# Explicit growth\ncrates/ui-egui +1\n!budget +1\n",
    );
    assert!(check(first.path(), base.path(), guard()).is_empty());
    assert!(!check(second.path(), base.path(), guard()).is_empty());
    // Main compares the merged shrink against its first parent, so no fold
    // commit is needed before this merge can pass the same guard.
    assert!(!check(shrink.path(), first.path(), guard()).is_empty());
    fragment(
        shrink.path(),
        "first.txt",
        "# Explicit growth\ncrates/ui-egui +1\n!budget +1\n",
    );
    assert!(check(shrink.path(), first.path(), guard()).is_empty());
}

#[test]
fn missing_corrupt_and_rewritten_bases_fail_closed() {
    let base = tree(10);
    let head = tree(10);
    fragment(
        base.path(),
        "existing.txt",
        "crates/ui-egui +1\n!budget +1\n",
    );
    assert!(!check(head.path(), base.path(), guard()).is_empty());
    fragment(
        head.path(),
        "existing.txt",
        "crates/ui-egui +2\n!budget +2\n",
    );
    assert!(!check(head.path(), base.path(), guard()).is_empty());
    fs::write(base.join(app_lines::BASELINE_FILE), "corrupt").unwrap();
    assert!(!check(head.path(), base.path(), guard()).is_empty());
    fs::remove_file(base.join(app_lines::BASELINE_FILE)).unwrap();
    assert!(!check(head.path(), base.path(), guard()).is_empty());
    // Lost its baseline and has no fragments either: still closed.
    fs::remove_dir_all(base.join(app_lines::POLICY.raises_dir())).unwrap();
    fs::remove_dir_all(head.join(app_lines::POLICY.raises_dir())).unwrap();
    assert!(!check(head.path(), base.path(), guard()).is_empty());
}

#[test]
fn an_existing_ratchet_with_no_trace_in_the_base_fails_closed() {
    let base = tree(10);
    let head = tree(10);
    fs::remove_file(base.join(app_lines::BASELINE_FILE)).unwrap();
    assert!(!base.join(app_lines::POLICY.raises_dir()).exists());
    assert!(!head.join(app_lines::POLICY.raises_dir()).exists());
    assert!(!check(head.path(), base.path(), guard()).is_empty());
}

#[test]
fn changed_baseline_cannot_forge_a_raise() {
    let base = tree(500);
    let head = tree(501);
    crate::guard_manifest::write_section(
        head.path(),
        app_lines::BASELINE_FILE,
        app_lines::POLICY.section,
        "!budget 1001\ncrates/ui-egui 1001\n",
    )
    .unwrap();
    assert!(!check(head.path(), base.path(), guard()).is_empty());
}

#[test]
fn forged_entries_fail() {
    let (base, head) = (tree(500), tree(499));
    fragment(head.path(), "branch.txt", "forged +2\n!budget +2\n");
    assert!(!check(head.path(), base.path(), guard()).is_empty());
}

#[test]
fn a_cut_claims_the_base_drift_but_never_licenses_growth() {
    // Base 500 under a ceiling of 600: drift 100, inside the slack.
    for (head_lines, cut, refusal) in [
        (450, 200, "grew by -50, this branch signed -200"),
        (501, 50, "grew by 1, this branch signed -50"),
    ] {
        let base = tree_at(500, 600);
        let head = tree_at(head_lines, 600);
        fragment(
            head.path(),
            "branch.txt",
            &format!("crates/ui-egui -{cut}\n!budget -{cut}\n"),
        );
        let findings = check(head.path(), base.path(), guard());
        assert!(
            findings
                .iter()
                .any(|finding| finding.line.contains(refusal)),
            "head {head_lines}, cut {cut}: {findings:?}"
        );
    }
}

#[test]
fn a_branch_that_shrinks_a_clean_base_past_the_slack_is_asked_to_tighten() {
    let base = tree_at(500, 500);
    let head = tree_at(250, 500);
    let findings = check(head.path(), base.path(), guard());
    assert!(!findings.is_empty());
    assert!(
        findings
            .iter()
            .all(|finding| finding.cleanup && finding.line.contains("tighten")),
        "{findings:?}"
    );
}

#[test]
fn the_cut_tighten_writes_passes_the_delta_check() {
    // Drift 100 sits inside the slack, so the base is clean.
    let base = tree_at(500, 600);
    let head = tree_at(250, 600);
    assert!(!check(head.path(), base.path(), guard()).is_empty());
    app_lines::tighten(head.path()).unwrap();
    assert!(check(head.path(), base.path(), guard()).is_empty());
}

#[test]
fn fold_never_authorizes_new_growth() {
    let base = tree(500);
    let head = tree(501);
    fragment(base.path(), "old.txt", "crates/ui-egui +10\n!budget +10\n");
    crate::guard_manifest::write_section(
        head.path(),
        app_lines::BASELINE_FILE,
        app_lines::POLICY.section,
        "!budget 1010\ncrates/ui-egui 1010\n",
    )
    .unwrap();
    assert!(!check(head.path(), base.path(), guard()).is_empty());
    fs::write(
        head.join("crates/ui-egui/src/lib.rs"),
        "fn line() {}\n".repeat(500),
    )
    .unwrap();
    assert!(check(head.path(), base.path(), guard()).is_empty());
}

#[test]
fn zero_net_fragments_can_be_folded() {
    let base = tree(500);
    let head = tree(500);
    fragment(
        base.path(),
        "old.txt",
        "crates/ui-egui +1\ncrates/ui-egui -1\n!budget +1\n!budget -1\n",
    );
    assert!(check(head.path(), base.path(), guard()).is_empty());
}

#[test]
fn downward_rewrite_cannot_hide_an_existing_fragment_edit() {
    let base = tree(500);
    let head = tree(500);
    fragment(base.path(), "old.txt", "crates/ui-egui +10\n!budget +10\n");
    fragment(head.path(), "old.txt", "crates/ui-egui +5\n!budget +5\n");
    crate::guard_manifest::write_section(
        head.path(),
        app_lines::BASELINE_FILE,
        app_lines::POLICY.section,
        "!budget 900\ncrates/ui-egui 900\n",
    )
    .unwrap();
    assert!(!check(head.path(), base.path(), guard()).is_empty());
}

#[test]
fn delta_keeps_the_absolute_file_ceiling() {
    let base = tree(1500);
    let head = tree(1500);
    let size_guard = crate::GUARDS.iter().find(|g| g.name == "size").unwrap();
    assert!(check(head.path(), base.path(), size_guard).is_empty());
    fs::write(
        head.join("crates/ui-egui/src/lib.rs"),
        "fn line() {}\n".repeat(1501),
    )
    .unwrap();
    assert!(!check(head.path(), base.path(), size_guard).is_empty());
}

#[test]
fn empty_and_canonical_head_base_paths_fail_closed() {
    let head = tree(500);
    assert!(
        check(head.path(), Path::new(""), guard())
            .iter()
            .any(|finding| finding.line == "base root must not be empty")
    );
    for base in [head.path().to_owned(), head.join(".")] {
        assert!(
            check(head.path(), &base, guard()).iter().any(
                |finding| finding.line == "base root must be a separate checkout from the head"
            )
        );
    }
}

/// A loose base in one ratchet must not excuse another's cleanup, so a
/// cleanup is settled by the ratchet that raised it.
#[test]
fn a_cleanup_belongs_to_the_ratchet_that_raised_it() {
    let (lines, tests) = (&app_lines::POLICY, &crate::ui_test_lines::LINES_POLICY);
    let stale = lines.stale(app_lines::ENTRY);
    assert!(lines.cleaned(&stale));
    assert!(!tests.cleaned(&stale));
    let over = lines.verdict(None, app_lines::ENTRY, 99).unwrap();
    assert!(!lines.cleaned(&over), "growth is never a cleanup");
}

/// A `!shape` line moves no number: amending one beside a
/// signed raise is not a baseline edit. Any number edit beside a raise is.
#[test]
fn a_directive_amendment_beside_a_raise_passes_but_a_number_edit_does_not() {
    let base = tree(500);
    let head = tree(501);
    let signed = |root: &Path, shape: &str, ceiling: usize| {
        let text = format!("!shape Root\t{shape}\n!budget {ceiling}\ncrates/ui-egui {ceiling}\n");
        crate::guard_manifest::write_section(
            root,
            app_lines::BASELINE_FILE,
            app_lines::POLICY.section,
            &text,
        )
        .unwrap();
    };
    signed(base.path(), "pub|struct |a : u8", 1000);
    fragment(head.path(), "branch.txt", "crates/ui-egui +1\n!budget +1\n");
    for shape in ["pub|struct |a : u8|b : u8", "x\n# #123: Root gains b"] {
        signed(head.path(), shape, 1000);
        let found = check(head.path(), base.path(), guard());
        assert!(found.is_empty(), "{shape}: {found:?}");
    }
    signed(head.path(), "pub|struct |a : u8|b : u8", 1001);
    let found = crate::lines(&check(head.path(), base.path(), guard()));
    assert!(
        found.contains("baseline changed outside a downward fold"),
        "{found}"
    );
}

/// The registry derives the lists once kept by hand beside it: the sections
/// a raise filename may name, and the ratchets a merge-base run compares.
#[test]
fn the_registry_derives_the_raise_sections_and_the_delta_ratchets() {
    let sections: BTreeSet<&str> = crate::ratchets().map(|r| r.policy.section).collect();
    let expected = [
        "app-lines",
        "docking",
        "extension-boundary",
        "ui-test-lines",
    ];
    assert_eq!(sections, BTreeSet::from(expected));
    let delta: BTreeSet<&str> = crate::ratchets()
        .filter(|r| r.delta.is_some())
        .map(|r| r.name)
        .collect();
    let expected = [
        "app-lines",
        "docking",
        "extension-boundary",
        "ui-test-lines",
    ];
    assert_eq!(delta, BTreeSet::from(expected));
}

/// A ratchet the branch introduces has no section on the base, so nothing
/// was signed there: no entry may grow past what the base measures. Once the
/// base holds it, growth needs a signed raise as any other ratchet's does.
#[test]
fn a_ratchet_new_to_the_branch_holds_what_the_base_measures() {
    let docking = crate::ratchets().find(|r| r.name == "docking").unwrap();
    let policy = docking.policy;
    let hosts = |root: &Path, count: usize| {
        let dir = root.join("crates/control-handlers/src");
        fs::create_dir_all(&dir).unwrap();
        let traits: String = (0..count)
            .map(|n| format!("pub trait Old{n}Host {{}}\n"))
            .collect();
        fs::write(dir.join("lib.rs"), traits).unwrap();
    };
    let section = |root: &Path, count: usize| {
        let entries = format!(
            "!budget {count}\nlent_host 0\nhost_trait {count}\nui_command_variant 0\n\
             handler_registration 0\nhost_effect_arm 0\n"
        );
        crate::guard_manifest::write_section(root, policy.baseline_file, policy.section, &entries)
            .unwrap();
    };
    let (base, head) = (tree(10), tree(10));
    hosts(base.path(), 1);
    hosts(head.path(), 1);
    section(head.path(), 1);
    assert!(compare(head.path(), base.path(), docking).is_ok());
    hosts(head.path(), 2);
    section(head.path(), 2);
    let grown = compare(head.path(), base.path(), docking).unwrap_err();
    assert!(
        grown
            .to_string()
            .contains("docking: host_trait grew by 1, this branch signed 0"),
        "{grown}"
    );
    section(base.path(), 1);
    let raised = compare(head.path(), base.path(), docking).unwrap_err();
    assert!(
        raised
            .to_string()
            .contains("baseline changed outside a downward fold"),
        "{raised}"
    );
    section(head.path(), 1);
    let dir = head.join(policy.raises_dir());
    fs::create_dir_all(&dir).unwrap();
    let raise = format!("{}signed.txt", policy.raise_prefix());
    fs::write(dir.join(raise), "# One more\nhost_trait +1\n!budget +1\n").unwrap();
    assert!(compare(head.path(), base.path(), docking).is_ok());
}
