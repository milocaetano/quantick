use super::*;
use std::fs;

/// A scratch ratchet in a registered section, so its raise files are
/// named as the real ones are.
const POLICY: Policy = Policy {
    baseline_file: "baseline.txt",
    section: "app-lines",
    threshold: 100,
    raised: true,
    slack: 10,
    budget_slack: 50,
    budget_headroom: 0,
    unit: "widgets",
    remedy: "over",
    budget_remedy: "budget",
    baseline_remedy: "syntax",
};

/// A scratch workspace holding one baseline section.
fn workspace(baseline: &str) -> crate::scratch_dir::ScratchDir {
    let dir = crate::scratch_dir::ScratchDir::new("ratchet");
    fs::write(
        dir.path().join("baseline.txt"),
        format!("[app-lines]\n{baseline}"),
    )
    .expect("baseline is writable");
    dir
}

#[test]
fn a_comment_and_a_blank_line_are_not_entries() {
    let dir = workspace("# a note\n\n!budget 100\nsrc/a.md 40\n");
    let recorded = POLICY.baseline(dir.path()).expect("baseline parses");
    assert_eq!(recorded.entries.len(), 1);
    assert_eq!(recorded.recorded(), 40);
    assert_eq!(recorded.budget.expect("budget parsed").allowed, 100);
}

#[test]
fn a_second_budget_line_is_refused_rather_than_silently_losing_one() {
    let dir = workspace("!budget 100\n!budget 200\n");
    let problem = POLICY.baseline(dir.path()).expect_err("two budgets");
    assert!(
        problem.to_string().contains("a second `!budget`"),
        "{problem}"
    );
}

#[test]
fn a_path_recorded_twice_is_refused_rather_than_charged_twice() {
    let dir = workspace("!budget 100\nsrc/a.md 40\nsrc/a.md 60\n");
    let problem = POLICY.baseline(dir.path()).expect_err("two entries");
    assert!(
        problem
            .to_string()
            .contains("is already recorded on line 3"),
        "{problem}"
    );
}

#[test]
fn a_count_that_is_not_a_number_names_its_line() {
    let dir = workspace("!budget 100\nsrc/a.md lots\n");
    let problem = POLICY.baseline(dir.path()).expect_err("bad count");
    assert!(problem.to_string().contains("baseline.txt:3"), "{problem}");
}

#[test]
fn the_unit_appears_in_the_verdict_so_a_finding_says_what_it_counted() {
    let over = POLICY
        .verdict(
            Some(&Entry {
                path: "a".into(),
                ceiling: 10,
                line: Some(0),
            }),
            "a",
            12,
        )
        .expect("over its ceiling");
    assert!(
        over.line.contains("12 widgets, ceiling 10 (+2)"),
        "{}",
        over.line
    );
}

#[test]
fn a_file_under_the_threshold_needs_no_entry() {
    assert!(POLICY.verdict(None, "a", 100).is_none());
    assert!(POLICY.verdict(None, "a", 101).is_some());
}

#[test]
fn a_file_under_its_ceiling_asks_for_nothing() {
    let entry = Entry {
        path: "a".into(),
        ceiling: 50,
        line: Some(0),
    };
    assert!(POLICY.verdict(Some(&entry), "a", 50).is_none());
    assert!(POLICY.verdict(Some(&entry), "a", 1).is_none());
    assert!(POLICY.verdict(Some(&entry), "a", 51).is_some());
}

#[test]
fn a_missing_budget_line_is_a_finding_rather_than_a_default() {
    let dir = workspace("src/a.md 40\nsrc/b.md 30\n");
    let recorded = POLICY.baseline(dir.path()).expect("baseline parses");
    let finding = POLICY
        .budget_verdict(&recorded, 0)
        .expect("no budget is a finding");
    assert!(finding.line.contains("nothing caps it"), "{}", finding.line);
}

/// One entry is its own budget, raised and cut with it; a `!budget` raise
/// against it is refused, and an entry only a raise names mints no budget.
#[test]
fn one_entry_is_its_own_budget() {
    let dir = workspace("src/a.md 90\n");
    raise(&dir, "feat-x.txt", "src/a.md +20\n");
    let recorded = POLICY.baseline(dir.path()).expect("baseline parses");
    let budget = recorded.budget.as_ref().expect("the entry is the budget");
    assert_eq!((budget.allowed, budget.line), (110, None));
    assert!(POLICY.budget_verdict(&recorded, 0).is_none());

    let counts = [("src/a.md".to_owned(), 40)];
    let applied = POLICY.tighten(dir.path(), &counts, 0).expect("tightens");
    assert_eq!(
        applied,
        ["  src/a.md: 110 -> 40"],
        "no budget cut of its own"
    );
    let recorded = POLICY.baseline(dir.path()).expect("the cut parses");
    assert_eq!(recorded.budget.expect("budget").allowed, 40);

    raise(&dir, "feat-y.txt", "src/a.md +5\n!budget +5\n");
    let problem = POLICY.baseline(dir.path()).expect_err("no budget line");
    assert!(problem.to_string().contains("its own budget"), "{problem}");

    let dir = workspace("# empty\n");
    raise(&dir, "x.txt", "src/a.md +5\n");
    let recorded = POLICY.baseline(dir.path()).expect("baseline parses");
    assert!(recorded.budget.is_none(), "a fragment minted a budget");
}

#[test]
fn a_raise_that_was_not_paid_for_is_over_budget() {
    let dir = workspace("!budget 50\nsrc/a.md 40\nsrc/b.md 30\n");
    let recorded = POLICY.baseline(dir.path()).expect("baseline parses");
    let finding = POLICY.budget_verdict(&recorded, 0).expect("over budget");
    assert!(
        finding
            .line
            .contains("total is 70, over the !budget of 50 (+20)"),
        "{}",
        finding.line
    );
    assert_eq!(finding.remedy, POLICY.budget_remedy);
}

#[test]
fn a_total_far_under_budget_asks_for_nothing() {
    let dir = workspace("!budget 200\nsrc/a.md 40\n");
    let recorded = POLICY.baseline(dir.path()).expect("baseline parses");
    assert!(POLICY.budget_verdict(&recorded, 0).is_none());
}

/// A cap that takes no raises leaves every raise file unread, its own and
/// any other policy's, so a file an older branch still carries breaks nothing.
#[test]
fn a_policy_that_takes_no_raises_leaves_raise_files_unread() {
    const CAP: Policy = Policy {
        raised: false,
        ..POLICY
    };
    let dir = workspace("src/a.md 90\n");
    raise(&dir, "feat-x.txt", "src/a.md +20\n");
    let other = dir.path().join("raises/retired-policy--feat-x.txt");
    fs::write(other, "not a raise\n").expect("raise file is writable");
    let recorded = CAP.baseline(dir.path()).expect("baseline parses");
    assert_eq!(recorded.entry("src/a.md").expect("entry").ceiling, 90);
    assert!(recorded.raise_files.is_empty());
    let recorded = POLICY.baseline(dir.path()).expect("others are skipped");
    assert_eq!(recorded.entry("src/a.md").expect("entry").ceiling, 110);
}

#[test]
fn an_entry_whose_file_the_scan_no_longer_sees_is_stale() {
    let dir = workspace("!budget 40\nsrc/gone.md 40\n");
    let recorded = POLICY.baseline(dir.path()).expect("baseline parses");
    let findings = POLICY.against(&recorded, &[], 0, &|_| false);
    assert!(
        findings
            .iter()
            .any(|f| f.line.contains("drop the stale entry")),
        "{findings:?}"
    );
}

#[test]
fn a_file_that_exists_but_did_not_measure_is_seen_and_keeps_its_ceiling() {
    let dir = workspace("!budget 40\nsrc/binary.md 40\n");
    let recorded = POLICY.baseline(dir.path()).expect("baseline parses");
    let findings = POLICY.against(&recorded, &[], 0, &|path| path == "src/binary.md");
    assert!(
        !findings.iter().any(|f| f.line.contains("stale")),
        "{findings:?}"
    );
}

/// A ceiling and the budget as the guard reads them, raises applied.
fn effective(dir: &crate::scratch_dir::ScratchDir, path: &str) -> (Option<usize>, usize) {
    let recorded = POLICY.baseline(dir.path()).expect("baseline parses");
    let ceiling = recorded.entry(path).map(|entry| entry.ceiling);
    (ceiling, recorded.budget.expect("budget").allowed)
}

#[test]
fn tighten_writes_a_cut_and_leaves_the_baseline_alone() {
    let before = "!budget 100\nsrc/a.md 90  # signed for the parser\n";
    let dir = workspace(before);
    let applied = POLICY
        .tighten(dir.path(), &[("src/a.md".into(), 20)], 0)
        .expect("tighten runs");
    let text = fs::read_to_string(dir.path().join("baseline.txt")).expect("readable");
    assert_eq!(
        text,
        format!("[app-lines]\n{before}"),
        "the baseline is never rewritten"
    );
    let cut = fs::read_to_string(dir.path().join("raises/app-lines--tighten.txt")).expect("cut");
    assert!(cut.contains("src/a.md -70\n!budget -80\n"), "{cut}");
    assert_eq!(effective(&dir, "src/a.md"), (Some(20), 20));
    assert!(
        applied.iter().any(|line| line.contains("90 -> 20")),
        "{applied:?}"
    );
}

#[test]
fn a_second_tighten_appends_to_the_branch_file() {
    let dir = workspace("!budget 100\nsrc/a.md 90\n");
    POLICY
        .tighten(dir.path(), &[("src/a.md".into(), 60)], 0)
        .expect("first tighten runs");
    POLICY
        .tighten(dir.path(), &[("src/a.md".into(), 30)], 0)
        .expect("second tighten runs");
    assert_eq!(effective(&dir, "src/a.md"), (Some(30), 30));
}

#[test]
fn tighten_never_raises_a_ceiling() {
    let dir = workspace("!budget 100\nsrc/a.md 40\n");
    POLICY
        .tighten(dir.path(), &[("src/a.md".into(), 900)], 0)
        .expect("tighten runs");
    assert_eq!(effective(&dir, "src/a.md").0, Some(40));
}

#[test]
fn tighten_follows_the_budget_down_but_only_past_the_budget_slack() {
    let dir = workspace("!budget 100\nsrc/a.md 90\n");
    POLICY
        .tighten(dir.path(), &[("src/a.md".into(), 10)], 0)
        .expect("tighten runs");
    assert_eq!(effective(&dir, "src/a.md").1, 10);
}

#[test]
fn tighten_leaves_a_budget_alone_when_the_gap_is_headroom_somebody_signed() {
    let dir = workspace("!budget 100\nsrc/a.md 90\n");
    POLICY
        .tighten(dir.path(), &[("src/a.md".into(), 60)], 0)
        .expect("tighten runs");
    // 60 is 40 under the budget, inside BUDGET_SLACK of 50.
    assert_eq!(effective(&dir, "src/a.md"), (Some(60), 100));
}

#[test]
fn an_entry_with_no_measurement_still_spends_its_ceiling_against_the_budget() {
    let dir = workspace("!budget 100\nsrc/a.md 90\nsrc/gone.md 10\n");
    POLICY
        .tighten(dir.path(), &[("src/a.md".into(), 10)], 0)
        .expect("tighten runs");
    // 10 measured plus the 10 the vanished entry still holds.
    assert_eq!(effective(&dir, "src/gone.md"), (Some(10), 20));
}

/// One raise file beside the scratch baseline.
fn raise(dir: &crate::scratch_dir::ScratchDir, name: &str, text: &str) {
    let file = dir.path().join(format!("raises/app-lines--{name}"));
    let parent = file.parent().expect("a raise file has a directory");
    fs::create_dir_all(parent).expect("raises directory is creatable");
    fs::write(file, text).expect("raise file is writable");
}

#[test]
fn a_raise_file_adds_to_the_entry_and_the_budget_it_names() {
    let dir = workspace("!budget 100\nsrc/a.md 90\n");
    raise(&dir, "feat-x.txt", "# why\nsrc/a.md +20\n!budget +20\n");
    raise(&dir, "feat-y.txt", "src/a.md +5\n!budget +5\n");
    let recorded = POLICY.baseline(dir.path()).expect("baseline parses");
    assert_eq!(recorded.entry("src/a.md").expect("entry").ceiling, 115);
    assert_eq!(recorded.budget.expect("budget").allowed, 125);
    assert_eq!(
        recorded.raise_files,
        [
            "raises/app-lines--feat-x.txt",
            "raises/app-lines--feat-y.txt"
        ]
    );
}

#[test]
fn a_raise_file_may_trade_one_entry_for_another_and_add_a_new_one() {
    let dir = workspace("!budget 100\nsrc/a.md 90\n");
    raise(&dir, "trade.txt", "src/a.md -30\nsrc/b.md +30\n");
    let recorded = POLICY.baseline(dir.path()).expect("baseline parses");
    assert_eq!(recorded.entry("src/a.md").expect("a").ceiling, 60);
    let added = recorded.entry("src/b.md").expect("b");
    assert_eq!((added.ceiling, added.line), (30, None));
    assert!(POLICY.budget_verdict(&recorded, 0).is_none());
}

#[test]
fn a_raise_without_a_sign_is_refused_rather_than_read_as_a_ceiling() {
    let dir = workspace("!budget 100\nsrc/a.md 90\n");
    raise(&dir, "x.txt", "src/a.md 120\n");
    let problem = POLICY.baseline(dir.path()).expect_err("unsigned");
    assert!(
        problem.to_string().contains("raises/app-lines--x.txt:1")
            && problem.to_string().contains("has no sign"),
        "{problem}"
    );
}

#[test]
fn a_cut_below_zero_and_a_budget_change_with_no_budget_are_refused() {
    let dir = workspace("!budget 100\nsrc/a.md 90\n");
    raise(&dir, "x.txt", "src/a.md -91\n");
    let problem = POLICY.baseline(dir.path()).expect_err("below zero");
    assert!(problem.to_string().contains("below zero"), "{problem}");

    let dir = workspace("src/a.md 90\n");
    raise(&dir, "x.txt", "!budget +1\n");
    let problem = POLICY.baseline(dir.path()).expect_err("no budget line");
    assert!(
        problem.to_string().contains("no `!budget` line"),
        "{problem}"
    );
}

#[test]
fn the_ratchet_owns_its_baseline_and_its_raise_files_only() {
    assert_eq!(POLICY.raises_dir(), "raises");
    assert!(POLICY.owns("baseline.txt"));
    assert!(POLICY.owns("raises/app-lines--feat-x.txt"));
    assert!(!POLICY.owns("raises/ui-test-lines--feat-x.txt"));
    assert!(!POLICY.owns("src/a.md"));
}

#[test]
fn tighten_with_nothing_to_lower_writes_nothing() {
    let dir = workspace("!budget 100\nsrc/a.md 90\n");
    raise(&dir, "x.txt", "src/a.md +10\n!budget +10\n");
    let applied = POLICY
        .tighten(dir.path(), &[("src/a.md".into(), 100)], 0)
        .expect("tighten runs");
    assert!(applied.is_empty(), "{applied:?}");
    assert!(!dir.path().join("raises/app-lines--tighten.txt").exists());
}

#[test]
fn tighten_cuts_a_raised_entry_from_its_raised_ceiling() {
    let dir = workspace("!budget 200\nsrc/a.md 90\nsrc/b.md 100\n");
    raise(&dir, "x.txt", "# signed for x\nsrc/b.md +10\n!budget +10\n");
    raise(&dir, "y.txt", "src/c.md +5  # new file\n!budget +5\n");
    POLICY
        .tighten(
            dir.path(),
            &[
                ("src/a.md".into(), 20),
                ("src/b.md".into(), 110),
                ("src/c.md".into(), 5),
            ],
            0,
        )
        .expect("tighten runs");
    assert!(dir.path().join("raises/app-lines--x.txt").is_file());
    let recorded = POLICY.baseline(dir.path()).expect("baseline parses");
    // 20 + 110 + 5 = 135, 80 under the raised budget of 215.
    assert_eq!(recorded.recorded(), 135);
    assert_eq!(recorded.budget.expect("budget").allowed, 135);
}

#[test]
fn a_cut_to_zero_drops_the_entry() {
    let dir = workspace("!budget 100\nsrc/a.md 90\nsrc/gone.md 10\n");
    raise(&dir, "x.txt", "src/gone.md -10\n!budget -10\n");
    let recorded = POLICY.baseline(dir.path()).expect("baseline parses");
    assert!(recorded.entry("src/gone.md").is_none());
    assert!(
        POLICY
            .against(&recorded, &[], 0, &|path| path == "src/a.md")
            .is_empty()
    );
}

/// A lone entry tightened to zero is a budget of zero, not a missing budget:
/// the next file to grow fails on the cap, and a fold writes `!budget 0`.
#[test]
fn a_lone_entry_cut_to_zero_leaves_a_budget_of_zero() {
    let dir = workspace("src/a.md 90\n");
    POLICY
        .tighten(dir.path(), &[("src/a.md".into(), 0)], 0)
        .expect("tightens");
    let recorded = POLICY.baseline(dir.path()).expect("the cut parses");
    assert!(recorded.entries.is_empty(), "{:?}", recorded.entries);
    assert_eq!(recorded.budget.as_ref().expect("budget").allowed, 0);
    assert!(POLICY.budget_verdict(&recorded, 0).is_none());
    let finding = POLICY
        .budget_verdict(&recorded, 1)
        .expect("growth past zero is over budget");
    assert_eq!(finding.remedy, "budget");
}

#[test]
fn a_nested_or_misnamed_raise_file_is_refused_rather_than_skipped() {
    let dir = workspace("!budget 100\nsrc/a.md 90\n");
    raise(&dir, "fix/branch.txt", "src/a.md +1\n");
    let problem = POLICY.baseline(dir.path()).expect_err("nested");
    assert!(
        problem
            .to_string()
            .contains("raises/app-lines--fix: a raise file is a flat"),
        "{problem}"
    );

    let dir = workspace("!budget 100\nsrc/a.md 90\n");
    raise(&dir, "feat-x.md", "src/a.md +1\n");
    let problem = POLICY.baseline(dir.path()).expect_err("not .txt");
    assert!(
        problem.to_string().contains("raises/app-lines--feat-x.md"),
        "{problem}"
    );
}

#[test]
fn a_budget_finding_names_the_raise_files_behind_its_number() {
    let dir = workspace("!budget 100\nsrc/a.md 90\n");
    raise(&dir, "x.txt", "src/a.md +30\n!budget +5\n");
    let recorded = POLICY.baseline(dir.path()).expect("baseline parses");
    let finding = POLICY.budget_verdict(&recorded, 0).expect("over budget");
    assert!(
        finding
            .line
            .contains("baseline.txt:2 plus 1 raise file(s) in raises/"),
        "{}",
        finding.line
    );
}

/// A walk that missed a path has no total. The sum of what it did see is
/// the flattering number, and returning it is how `--report` came to print
/// 0 for a scan that had failed outright.
#[test]
fn a_walk_that_missed_a_path_has_no_total() {
    let counts = [("src/a.md".to_owned(), 7), ("src/b.md".to_owned(), 5)];
    assert_eq!(complete_total(&counts, &[]), Ok(12));
    let missed = ["  src/c.md: could not be read: denied".to_owned()];
    let failure = complete_total(&counts, &missed).expect_err("a missed path is a failure");
    assert_eq!(
        failure.missed,
        missed.to_vec(),
        "the failure lists what was missed"
    );
    assert_eq!(
        failure.to_string(),
        "1 path(s) could not be measured:
  src/c.md: could not be read: denied"
    );
}
