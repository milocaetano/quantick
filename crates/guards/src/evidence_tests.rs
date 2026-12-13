use super::*;
use std::fs;

#[test]
fn goal_files_and_evidence_folders_are_in_scope() {
    for path in [
        ".claude/GOAL.md",
        ".claude/GOAL-archive-mission-tiers.md",
        ".claude/GOAL-source-campaign-recovery.md",
        ".claude/evidence/run/capture.png",
        "docs/evidence/right-drag/four-checks.txt",
        "docs/workflow/evidence/exercises-a.md",
        "docs/quality/incremental-lane-evidence.md",
    ] {
        assert!(forbidden(path), "{path} should be refused");
    }
}

#[test]
fn maintained_documents_and_product_code_are_not() {
    for path in [
        ".claude/skills/implement/SKILL.md",
        ".claude/skills/GOAL-notes/SKILL.md",
        "docs/control-plane/windows-authority-evidence.md",
        "docs/quality/session-length.md",
        "crates/control/src/evidence.rs",
        "tools/edit_loop/evidence.py",
    ] {
        assert!(!forbidden(path), "{path} should pass");
    }
}

/// The whole rule on a real repository: a tracked archive and an
/// untracked dossier Git would add are findings, the ignored live goal is
/// not, and the hook answers the same as the scan for each of them.
#[test]
fn only_what_git_would_carry_is_refused_and_the_hook_agrees() {
    let root = crate::scratch_dir::ScratchDir::new("evidence-guard");
    let (code, _) = git(root.path(), &["init", "-q"]).expect("git runs");
    assert_eq!(code, 0, "git init succeeds");
    fs::create_dir_all(root.join(".claude")).expect("dirs are creatable");
    fs::create_dir_all(root.join("docs/quality")).expect("dirs are creatable");
    fs::write(root.join(".gitignore"), ".claude/GOAL.md\n").expect("writable");
    fs::write(root.join(".claude/GOAL.md"), "live goal\n").expect("writable");
    fs::write(root.join(".claude/GOAL-archive-old.md"), "archive\n").expect("writable");
    fs::write(root.join("docs/quality/run-evidence.md"), "dossier\n").expect("writable");
    fs::write(root.join("docs/quality/notes.md"), "kept\n").expect("writable");
    let (code, _) = git(root.path(), &["add", ".claude/GOAL-archive-old.md"]).expect("git runs");
    assert_eq!(code, 0, "git add succeeds");

    let lines: Vec<String> = check(root.path()).into_iter().map(|f| f.line).collect();
    assert_eq!(
        lines,
        [
            ".claude/GOAL-archive-old.md: execution evidence or a goal file Git would carry",
            "docs/quality/run-evidence.md: execution evidence or a goal file Git would carry",
        ],
    );
    for relative in [
        ".claude/GOAL.md",
        ".claude/GOAL-archive-old.md",
        "docs/quality/run-evidence.md",
        "docs/quality/notes.md",
    ] {
        let from_scan: Vec<_> = check(root.path())
            .into_iter()
            .filter(|f| f.line.starts_with(&format!("{relative}:")))
            .collect();
        assert_eq!(
            check_file(root.path(), relative),
            from_scan,
            "the hook and the scan disagree about {relative}"
        );
    }
}

/// A tree Git cannot list is a finding, never a silent pass.
#[test]
fn a_tree_git_cannot_list_is_reported() {
    // The scratch directory lives under the system temporary directory,
    // which is not inside any repository.
    let root = crate::scratch_dir::ScratchDir::new("evidence-guard-no-repo");
    let lines: Vec<String> = check(root.path()).into_iter().map(|f| f.line).collect();
    assert_eq!(lines.len(), 1, "{lines:#?}");
    assert!(lines[0].contains("could not be listed"), "{}", lines[0]);
}

#[test]
fn the_workspace_itself_is_clean() {
    let findings = check(&crate::workspace_root());
    assert!(findings.is_empty(), "{findings:#?}");
}
