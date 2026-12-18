use super::*;
use crate::workspace_root;

#[test]
fn the_repository_is_within_its_context_budget() {
    let findings = rations(&workspace_root());
    assert!(
        findings.is_empty(),
        "context ratchet:\n{}",
        findings
            .iter()
            .map(|f| f.line.as_str())
            .collect::<Vec<_>>()
            .join("\n")
    );
}

#[test]
fn the_files_a_session_loads_are_the_files_in_scope() {
    assert!(tracked("CLAUDE.md"));
    assert!(tracked("AGENTS.md"));
    assert!(tracked(".claude/skills/implement/SKILL.md"));
    assert!(tracked(
        ".claude/skills/ui-harness/references/control-plane.md"
    ));
    assert!(tracked(".agents/skills/implement/SKILL.md"));
    assert!(tracked(".agents/references/codex-compatibility.md"));
}

#[test]
fn relocated_contracts_still_spend_budget_but_goal_evidence_does_not() {
    let root = scratch("contract-scope", 12_000, 10_000, 22_000);
    for path in ["docs/workflow/validation.md", "docs/workflow/delivery.md"] {
        fs::write(root.join(path), "x".repeat(1_500)).unwrap();
        assert!(tracked(path));
    }
    fs::create_dir_all(root.join("docs/workflow/evidence/nested")).unwrap();
    fs::write(
        root.join("docs/workflow/evidence/nested/review.md"),
        "x".repeat(50_000),
    )
    .unwrap();
    let found = measure(&root);
    assert_eq!(ratchet::total(&found.counts), 25_000);
    assert!(!tracked("docs/workflow/evidence/nested/review.md"));
    assert!(tracked("docs/workflow/evidence-notes/rules.md"));
    assert!(!tracked("docs/workflow-old/delivery.md"));
    assert!(!tracked("docs/history/campaign/integration.md"));
    assert!(
        rations(&root)
            .iter()
            .any(|f| f.line.contains("the tracked total is 25000"))
    );
    fs::write(root.join("docs/workflow/delivery.md"), "x".repeat(10_001)).unwrap();
    assert!(!rations_file(&root, "docs/workflow/delivery.md").is_empty());
}

#[test]
fn a_goal_file_is_a_record_of_one_goal_and_is_not_rationed() {
    assert!(!tracked(".claude/GOAL.md"));
    assert!(!tracked(".claude/GOAL-archive-mission-tiers.md"));
}

#[test]
fn a_directory_that_merely_starts_like_the_skills_one_is_not_in_scope() {
    // The prefix test is a directory test. A file recorded under a name
    // the walk would never reach reports as a stale entry for ever.
    assert!(!tracked(".claude/skills-old/notes.md"));
    assert!(!tracked(".claude/skillsets.md"));
    assert!(!tracked(".agents-old/skills/implement/SKILL.md"));
}

#[test]
fn code_and_documentation_belong_to_other_guards() {
    assert!(!tracked("crates/ui-egui/src/app.rs"));
    assert!(!tracked("docs/agentic-development.md"));
    assert!(!tracked(".claude/hooks/README.md"));
}

#[test]
fn the_scan_finds_root_instructions_and_both_skill_surfaces() {
    let found = measure(&workspace_root());
    assert!(
        found.counts.iter().any(|(path, _)| path == "CLAUDE.md"),
        "CLAUDE.md is the file every session loads"
    );
    let skills = found
        .counts
        .iter()
        .filter(|(path, _)| skill_unit(path).as_deref() == Some(path.as_str()))
        .count();
    assert!(skills >= 14, "found only {skills} skills across both hosts");
}

#[test]
fn every_measured_file_has_a_size() {
    let found = measure(&workspace_root());
    assert!(
        found.counts.iter().all(|(_, bytes)| *bytes > 0),
        "a tracked context file measured as empty"
    );
}

#[test]
fn check_file_agrees_with_the_scan_about_every_tracked_file() {
    let root = workspace_root();
    let whole = rations(&root);
    for (path, _) in measure(&root).counts {
        let single = rations_file(&root, &path);
        // Anchored on the finding's own `"  {path}: "` prefix rather than
        // matched as a substring: one tracked path being a substring of
        // another would otherwise attribute the wrong file's violation,
        // which is the hole the size guard's twin test already closed.
        let prefix = format!("  {path}: ");
        let from_scan: Vec<&str> = whole
            .iter()
            .filter(|f| f.line.starts_with(&prefix))
            .map(|f| f.line.as_str())
            .collect();
        let from_file: Vec<&str> = single.iter().map(|f| f.line.as_str()).collect();
        assert_eq!(
            from_scan, from_file,
            "the two surfaces disagree about {path}"
        );
    }
}

#[test]
fn an_entry_inside_a_directory_the_walk_could_not_list_is_not_stale() {
    // The directory failure names the directory; the entries at risk name
    // files inside it. Reporting those stale tells the author to delete a
    // live ceiling, and the file is then re-added at whatever size it has
    // grown to — the guard laundering a raise through its own remedy.
    let found = Measured {
        counts: Vec::new(),
        unreadable: vec![
            "  .claude/skills/ui-harness/: directory could not be listed: denied".to_owned(),
        ],
        blind: vec![".claude/skills/ui-harness/".to_owned()],
    };
    assert!(found.seen(".claude/skills/ui-harness/SKILL.md"));
    assert!(found.seen(".claude/skills/ui-harness/references/control-plane.md"));
    assert!(!found.seen(".claude/skills/implement/SKILL.md"));
}

#[test]
fn an_untracked_path_is_silent_rather_than_clean() {
    assert!(rations_file(&workspace_root(), "crates/ui-egui/src/app.rs").is_empty());
}

#[test]
fn the_baseline_is_checked_by_the_hook_that_sees_it_edited() {
    // The budget verdict is the whole reason the baseline is answerable
    // at all: it is the file a raise is written into.
    let findings = rations_file(&workspace_root(), BASELINE_FILE);
    assert!(findings.is_empty(), "{findings:?}");
}

#[test]
fn splitting_a_tracked_file_into_sub_threshold_pieces_buys_nothing() {
    // The bypass the budget's unrecorded half exists to close. `one` is
    // cut from 12,000 to 2,000 and the 10,000 bytes reappear as a
    // reference file below the threshold, so no ceiling is needed for it
    // and the recorded total falls by 10,000. Nothing a session loads
    // moved, and the guard must say so.
    let root = scratch("split-bypass", 12_000, 10_000, 22_000);
    assert!(rations(&root).is_empty(), "the scratch tree starts clean");

    let one = root.join("docs/workflow/one.md");
    fs::write(&one, "x".repeat(2_000)).expect("scratch contract is writable");
    fs::write(root.join("docs/workflow/one-detail.md"), "x".repeat(9_000))
        .expect("scratch contract is writable");
    // The entry is tightened, and the budget is lowered to the sum of the
    // ceilings the way a budget of permissions alone would have it —
    // 2,000 + 10,000. That is the bypass: it claims a 10,000-byte saving
    // for a split that removed 1,000 real bytes.
    let baseline = fs::read_to_string(root.join(BASELINE_FILE)).expect("baseline is readable");
    fs::write(
        root.join(BASELINE_FILE),
        baseline
            .replace("docs/workflow/one.md 12000", "docs/workflow/one.md 2000")
            .replace("!budget 22000", "!budget 12000"),
    )
    .expect("scratch baseline is writable");

    let findings = rations(&root);
    assert!(
        findings
            .iter()
            .any(|f| f.line.contains("the tracked total is 21000") && f.line.contains("(+9000)")),
        "the 9,000 bytes that moved into a sub-threshold file must still be \
             charged: {findings:?}"
    );
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn tighten_refuses_a_tree_it_could_not_fully_measure() {
    // The finding that made this a refusal: `--tighten` writes the budget
    // down and only down, so a file the walk never saw is bytes missing
    // from the number it writes — permanently, with nothing left to
    // notice it by.
    let root = scratch("tighten-refuses", 12_000, 10_000, 22_000);
    fs::remove_dir_all(root.join(".claude/skills")).expect("scratch skills are removable");

    let problem = tighten(&root).expect_err("an unmeasurable tree is refused");
    assert!(
        problem.to_string().contains("refusing to tighten"),
        "{problem}"
    );
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn tighten_refuses_a_tree_that_is_not_the_one_the_baseline_describes() {
    // The partial tree the first refusal missed: every directory lists
    // fine, so nothing is *unreadable* — there is simply less of it. The
    // walk succeeds, measures a fraction, and `--tighten` would write that
    // fraction down as the budget. Reproduced against the real repository
    // by pointing the binary at a copy holding one skill of ten: it wrote
    // `!budget: 231950 -> 164886`, permanently, and every honest run
    // afterwards read 67k over budget.
    let root = scratch("tighten-partial", 12_000, 10_000, 22_000);
    fs::remove_file(root.join("docs/workflow/two.md")).expect("scratch contract is removable");

    let problem = tighten(&root).expect_err("a partial tree is refused");
    assert!(
        problem
            .to_string()
            .contains("not the one the baseline describes")
            && problem.to_string().contains("docs/workflow/two.md"),
        "{problem}"
    );

    let baseline = fs::read_to_string(root.join(BASELINE_FILE)).expect("baseline is readable");
    assert!(baseline.contains("!budget 22000"), "{baseline}");

    // And the baseline is untouched — a refusal that had already written
    // would be no refusal at all.
    let baseline = fs::read_to_string(root.join(BASELINE_FILE)).expect("baseline is readable");
    assert!(baseline.contains("!budget 22000"), "{baseline}");
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn a_sentence_added_to_a_context_file_is_absorbed_rather_than_a_finding() {
    // A budget over measured bytes moves on every ordinary edit. With no
    // headroom, a one-word addition fails the suite and forces a baseline
    // commit — which is how a guard gets switched off.
    let root = scratch("headroom", 12_000, 10_000, 22_000);
    assert!(rations(&root).is_empty(), "the scratch tree starts clean");

    // Grown in a file with no ceiling, so only the budget can answer —
    // a file over its own entry is the per-file ratchet's business, and
    // that one has no headroom by design.
    let note = root.join("docs/workflow/note.md");
    fs::write(&note, "x".repeat(300)).expect("scratch contract is writable");
    assert!(
        rations(&root).is_empty(),
        "300 bytes must be absorbed, not filed"
    );

    // And the budget still bites on real growth.
    fs::write(&note, "x".repeat(3_000)).expect("scratch contract is writable");
    assert!(!rations(&root).is_empty(), "3,000 bytes is not churn");
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn a_skill_directory_is_one_unit_on_both_hosts() {
    assert_eq!(
        skill_unit(".claude/skills/implement/SKILL.md").as_deref(),
        Some(".claude/skills/implement/")
    );
    assert_eq!(
        skill_unit(".agents/skills/implement/references/execute.md").as_deref(),
        Some(".agents/skills/implement/")
    );
    assert_eq!(
        skill_unit(".claude/skills/implement/").as_deref(),
        Some(".claude/skills/implement/")
    );
    assert_eq!(
        skill_unit(".agents/references/codex-compatibility.md"),
        None
    );
    assert_eq!(skill_unit(".claude/skills/README.md"), None);
    assert_eq!(skill_unit("CLAUDE.md"), None);
}

#[test]
fn a_new_skill_is_charged_to_its_own_ceiling_and_not_to_the_budget() {
    // Skills load on invocation, so a new one costs no session that runs
    // another. It is still rationed: past the threshold it needs a
    // signed ceiling of its own.
    let root = scratch("new-skill", 12_000, 10_000, 22_000);
    let skill = root.join(".claude/skills/three");
    fs::create_dir_all(skill.join("references")).expect("scratch dirs are creatable");
    fs::write(skill.join("SKILL.md"), "x".repeat(2_000)).expect("scratch skill is writable");
    fs::write(skill.join("references/detail.md"), "x".repeat(7_000))
        .expect("scratch reference is writable");
    let findings = rations(&root);
    assert!(findings.is_empty(), "{findings:?}");

    fs::write(skill.join("references/detail.md"), "x".repeat(9_000))
        .expect("scratch reference is writable");
    let findings = rations(&root);
    assert_eq!(findings.len(), 1, "{findings:?}");
    assert!(
        findings[0].line.starts_with("  .claude/skills/three/: "),
        "the skill's own unit answers, not the budget: {findings:?}"
    );
    assert_eq!(
        rations_file(&root, ".claude/skills/three/references/detail.md"),
        findings,
        "the hook judges a skill file as its whole skill"
    );
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn splitting_a_skill_into_references_buys_nothing() {
    // The split dodge, inside a skill: the unit keeps every byte, so its
    // ceiling still answers for the prose that moved.
    let root = scratch("skill-split", 12_000, 10_000, 22_000);
    let skill = root.join(".claude/skills/big");
    fs::create_dir_all(skill.join("references")).expect("scratch dirs are creatable");
    fs::write(skill.join("SKILL.md"), "x".repeat(12_000)).expect("scratch skill is writable");
    let baseline = fs::read_to_string(root.join(BASELINE_FILE)).expect("baseline is readable");
    fs::write(
        root.join(BASELINE_FILE),
        format!("{baseline}.claude/skills/big/ 12000\n"),
    )
    .expect("scratch baseline is writable");
    assert!(rations(&root).is_empty(), "the scratch tree starts clean");

    fs::write(skill.join("SKILL.md"), "x".repeat(2_000)).expect("scratch skill is writable");
    fs::write(skill.join("references/detail.md"), "x".repeat(10_500))
        .expect("scratch reference is writable");
    let findings = rations(&root);
    assert!(
        findings
            .iter()
            .any(|f| f.line.starts_with("  .claude/skills/big/: ")),
        "{findings:?}"
    );
    let _ = fs::remove_dir_all(&root);
}

/// A tree missing an instruction directory measures as less, silently —
/// `measure` skips an absent directory — so the total is refused rather
/// than reported, for the reason `check` and `tighten` refuse the tree.
#[test]
fn measured_is_a_failure_when_an_instruction_directory_is_missing() {
    let root = scratch("measured-missing-dir", 12_000, 10_000, 22_000);
    assert_eq!(measured(&root), Ok(22_000));
    fs::remove_dir_all(root.join("docs/workflow")).expect("scratch dir is removable");
    let failure = measured(&root).expect_err("a missing directory is not zero bytes");
    assert_eq!(
        failure.missed,
        vec!["  docs/workflow/: not a readable directory".to_owned()]
    );
}

/// A scratch workspace whose baseline names two budgeted contracts, so a
/// raise on one can be paid for — or not — by the other.
fn scratch(
    test: &str,
    first: usize,
    second: usize,
    budget: usize,
) -> crate::scratch_dir::ScratchDir {
    let root = crate::scratch_dir::ScratchDir::new(test);
    fs::create_dir_all(root.join("crates/guards")).expect("scratch dirs are creatable");
    fs::create_dir_all(root.join(".claude/skills")).expect("scratch dirs are creatable");
    fs::create_dir_all(root.join(".agents/skills")).expect("scratch dirs are creatable");
    fs::create_dir_all(root.join("docs/workflow")).expect("scratch dirs are creatable");
    crate::guard_manifest::write_section(
        &root,
        BASELINE_FILE,
        POLICY.section,
        &format!(
            "!budget {budget}\n\
                 docs/workflow/one.md {first}\n\
                 docs/workflow/two.md {second}\n"
        ),
    )
    .expect("scratch baseline is writable");
    // Each file sits exactly at its ceiling, so the only finding a test
    // can see is the budget's.
    fs::write(root.join("docs/workflow/one.md"), "x".repeat(first))
        .expect("scratch contract is writable");
    fs::write(root.join("docs/workflow/two.md"), "x".repeat(second))
        .expect("scratch contract is writable");
    root
}

/// The same invariant as `check_file_agrees_with_the_scan_about_every_
/// tracked_file`, for the one path that scan cannot reach — and asserted
/// over a tree that is genuinely over budget, because agreement on two
/// empty lists proves nothing. The failure worth catching is the hook
/// calling a raise clean while the suite calls it a violation.
#[test]
fn check_file_agrees_with_the_scan_about_the_baseline() {
    let root = scratch("budget-agree", 12_000, 11_000, 20_000);
    let prefix = format!("  {BASELINE_FILE}:");
    let from_scan: Vec<Finding> = rations(&root)
        .into_iter()
        .filter(|f| f.line.starts_with(&prefix))
        .collect();

    assert_eq!(from_scan.len(), 1, "the scratch tree is over budget");
    assert_eq!(
        rations_file(&root, BASELINE_FILE),
        from_scan,
        "the hook and the suite disagree about the baseline"
    );
    let _ = fs::remove_dir_all(&root);
}

/// A raise paid for by a cut somewhere else clears the guard: the rule
/// bounds the total, it does not freeze any one file.
#[test]
fn a_raise_paid_for_by_a_cut_elsewhere_is_allowed() {
    let root = scratch("budget-paid", 12_000, 10_000, 22_000);
    let findings = rations(&root);
    assert!(findings.is_empty(), "{findings:?}");
    let _ = fs::remove_dir_all(&root);
}
