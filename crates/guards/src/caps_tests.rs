use super::*;
use crate::scratch_dir::ScratchDir;

const POLICY: Policy = Policy {
    section: "probe",
    unit: "widgets",
    remedy: "fewer widgets",
    section_remedy: "fix the section",
};

/// A scratch manifest holding `body` as the probe section.
fn manifest(body: &str) -> ScratchDir {
    let root = ScratchDir::new("caps");
    crate::guard_manifest::write_section(root.path(), MANIFEST_FILE, POLICY.section, body)
        .expect("the manifest is writable");
    root
}

#[test]
fn comments_blank_lines_and_shapes_are_not_caps() {
    let root = manifest("# why\n\n!shape Root\tpub|a : u8\ncrates/a 3 # with room\n");
    let caps = POLICY.read(root.path()).expect("the section reads");
    let expected = Cap {
        name: "crates/a".to_owned(),
        count: 3,
    };
    assert_eq!(caps, [expected]);
}

/// Each malformed line fails with its place, never drops a cap in silence.
#[test]
fn a_line_that_is_not_one_cap_names_its_place() {
    for (body, reason) in [
        ("a 1\nlone\n", "expected `<name> <count>`"),
        ("a 1\nb many\n", "`many` is not a count"),
        ("a 1\na 2\n", "`a` is already recorded"),
    ] {
        let root = manifest(body);
        let problem = POLICY.read(root.path()).expect_err(body);
        let finding = POLICY.unread(&problem);
        let place = format!("  {MANIFEST_FILE}:3: {reason}");
        assert!(finding.line.starts_with(&place), "{body:?}: {finding:?}");
        assert_eq!(finding.remedy, POLICY.section_remedy);
    }
    let empty = ScratchDir::new("caps-missing");
    assert!(POLICY.read(empty.path()).is_err(), "no manifest at all");
}

#[test]
fn only_growth_a_missing_cap_and_an_unknown_cap_are_findings() {
    for (body, actual, expected) in [
        ("a 3\n", 0, ""),
        ("a 3\n", 3, ""),
        ("a 3\n", 5, "  a: 5 widgets, cap 3 (+2)"),
        ("a 0\n", 1, "  a: 1 widgets, cap 0 (+1)"),
        ("", 0, ""),
        ("", 1, "  a: 1 widgets, and no cap in [probe]"),
        ("a 3\nb 1\n", 3, "  b: a cap in [probe]"),
        ("a 3\n!budget 3\n", 3, "  !budget: a cap in [probe]"),
    ] {
        let root = manifest(body);
        let caps = POLICY.read(root.path()).expect("the section reads");
        let found = crate::lines(&POLICY.against(&caps, &[("a".to_owned(), actual)]));
        assert_eq!(found.is_empty(), expected.is_empty(), "{body:?}: {found}");
        assert!(found.starts_with(expected), "{body:?}: {found}");
    }
}
