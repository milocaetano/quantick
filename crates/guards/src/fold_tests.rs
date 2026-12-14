use super::*;
use crate::scratch_dir::ScratchDir;

/// A line another reader of a shared baseline owns: fold must keep it.
const CAP_WITH_SHAPE: &str = "!shape Fixture\tpub|struct |bars : usize\n";

fn tree() -> ScratchDir {
    let root = ScratchDir::new("fold");
    fs::create_dir_all(root.join("crates/guards")).unwrap();
    for policy in GUARDS.iter().flat_map(|g| g.ratchets).map(|r| r.policy) {
        fs::write(
            root.join(policy.baseline_file),
            format!("# Signed cap\n{CAP_WITH_SHAPE}!budget 100\nfixture 100\n"),
        )
        .unwrap();
        fs::create_dir_all(root.join(policy.raises_dir())).unwrap();
        fs::write(
            root.join(policy.raises_dir()).join("a-positive.txt"),
            "fixture +10\nnew +2\n!budget +12\n",
        )
        .unwrap();
        fs::write(
            root.join(policy.raises_dir()).join("b-negative.txt"),
            "fixture -20\n!budget -20\n",
        )
        .unwrap();
    }
    root
}

#[test]
fn fold_preserves_effective_ceilings_and_retries_are_inert() {
    let root = tree();
    run(root.path()).unwrap();
    for policy in GUARDS.iter().flat_map(|g| g.ratchets).map(|r| r.policy) {
        let baseline = policy.baseline(root.path()).unwrap();
        assert_eq!(baseline.entry("fixture").unwrap().ceiling, 90);
        assert_eq!(baseline.entry("new").unwrap().ceiling, 2);
        assert_eq!(baseline.budget.unwrap().allowed, 92);
        assert!(baseline.raise_files.is_empty());
        let first = fs::read(root.join(policy.baseline_file)).unwrap();
        assert!(first.starts_with(format!("# Signed cap\n{CAP_WITH_SHAPE}").as_bytes()));
        run(root.path()).unwrap();
        assert_eq!(fs::read(root.join(policy.baseline_file)).unwrap(), first);
    }
}

#[test]
fn invalid_policy_prevents_any_fold_writes() {
    let root = tree();
    fs::write(root.join(crate::cycle::BASELINE_FILE), "corrupt\n").unwrap();
    assert!(run(root.path()).is_err());
    assert_eq!(
        fs::read_to_string(root.join(crate::app_lines::BASELINE_FILE)).unwrap(),
        format!("# Signed cap\n{CAP_WITH_SHAPE}!budget 100\nfixture 100\n")
    );
    assert_eq!(
        crate::app_lines::POLICY
            .baseline(root.path())
            .unwrap()
            .raise_files
            .len(),
        2
    );
}
