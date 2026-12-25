use super::*;

fn fixture(name: &str) -> crate::scratch_dir::ScratchDir {
    let root = crate::scratch_dir::ScratchDir::new(name);
    for dir in DIRS {
        fs::create_dir_all(root.join(dir)).unwrap();
    }
    fs::create_dir_all(root.join(".github")).unwrap();
    for file in ROOT_FILES {
        fs::write(root.join(file), "").unwrap();
    }
    fs::create_dir_all(root.join("docs/workflow")).unwrap();
    fs::write(root.join("docs/workflow/delivery.md"), "Contract").unwrap();
    root
}

#[test]
fn deletion_and_rename_break_incoming_contract_links() {
    let root = fixture("context-links-rename");
    fs::write(
        root.join("CLAUDE.md"),
        "[contract](docs/workflow/delivery.md#validation)",
    )
    .unwrap();
    assert!(check(&root).is_empty());
    fs::rename(
        root.join("docs/workflow/delivery.md"),
        root.join("docs/workflow/moved.md"),
    )
    .unwrap();
    let findings = check(&root);
    assert_eq!(findings.len(), 1);
    assert!(findings[0].line.contains("CLAUDE.md:1"));
    let guard = crate::GUARDS
        .iter()
        .find(|g| g.name == "generated")
        .unwrap();
    assert!(
        (guard.check_file)(&root, "docs/workflow/delivery.md")
            .iter()
            .any(|f| f.line.contains("CLAUDE.md:1: missing relative link target")),
        "the registered generated guard reports it at edit time"
    );
    fs::write(root.join("CLAUDE.md"), "[contract](docs/workflow/moved.md)").unwrap();
    assert!(check(&root).is_empty());
    fs::remove_file(root.join("docs/workflow/moved.md")).unwrap();
    assert_eq!(check(&root).len(), 1);
}

#[test]
fn each_surface_resolves_from_its_own_directory() {
    let root = fixture("context-links-relative");
    for file in [
        "CONTRIBUTING.md",
        ".github/PULL_REQUEST_TEMPLATE.md",
        ".claude/skills/guide.md",
        ".agents/guide.md",
        "docs/guide.md",
    ] {
        fs::write(root.join(file), "[missing](absent.md)").unwrap();
    }
    assert_eq!(check(&root).len(), 5);
    fs::write(
        root.join(".claude/skills/guide.md"),
        "[contract](../../docs/workflow/delivery.md)",
    )
    .unwrap();
    assert_eq!(check(&root).len(), 4);
    fs::write(
        root.join(".github/PULL_REQUEST_TEMPLATE.md"),
        "<!-- Read [contract](../docs/workflow/delivery.md). -->",
    )
    .unwrap();
    assert_eq!(check(&root).len(), 3);
}

#[test]
fn examples_remote_links_and_evidence_are_not_dependencies() {
    let root = fixture("context-links-examples");
    fs::write(root.join("CLAUDE.md"), "[remote](https://example.com/missing.md) [anchor](#local)\n`[example](missing.md)`\n```md\n[example](missing.md)\n```\n~~~md\n[example](missing.md)\n~~~\n    [example](missing.md)\n").unwrap();
    fs::create_dir_all(root.join("docs/workflow/evidence")).unwrap();
    fs::write(
        root.join("docs/workflow/evidence/review.md"),
        "[historical](missing.md)",
    )
    .unwrap();
    assert!(check(&root).is_empty());
}

#[test]
fn a_missing_entrypoint_or_source_tree_is_not_a_clean_scan() {
    let root = fixture("context-links-missing-source");
    fs::remove_file(root.join("CONTRIBUTING.md")).unwrap();
    fs::remove_dir(root.join(".agents")).unwrap();
    let findings = check(&root);
    assert_eq!(findings.len(), 2);
    assert!(findings.iter().any(|f| f.line.contains("CONTRIBUTING.md")));
    assert!(findings.iter().any(|f| f.line.contains(".agents")));
}

#[test]
fn reference_definitions_titles_angles_and_code_labels_are_checked() {
    assert_eq!(
        destinations("[`contract`](../delivery.md#section) [other](<a b.md> \"Title\")"),
        vec!["../delivery.md#section", "a b.md"]
    );
    assert_eq!(
        destinations("[contract]: delivery.md \"Contract\""),
        vec!["delivery.md"]
    );
    assert_eq!(destinations("[contract](name(v2).md)"), vec!["name(v2).md"]);
}
