use super::*;
use crate::scratch_dir::ScratchDir;
use std::fs;

/// A scratch workspace: one manifest per `(crate, manifest body)`, and
/// the exemption file.
fn workspace(crates: &[(&str, String)], exemptions: &str) -> ScratchDir {
    let root = ScratchDir::new("single-consumer");
    for (name, body) in crates {
        let dir = root.join(format!("crates/{name}"));
        fs::create_dir_all(&dir).expect("crate dir is creatable");
        fs::write(
            dir.join("Cargo.toml"),
            format!("[package]\nname = \"{name}\"\n\n{body}"),
        )
        .expect("manifest is writable");
    }
    fs::create_dir_all(root.join("crates/guards")).expect("guards dir is creatable");
    fs::write(root.join(EXEMPTIONS_FILE), exemptions).expect("exemptions are writable");
    root
}

fn uses(names: &[&str]) -> String {
    let mut body = String::from("[dependencies]\n");
    for name in names {
        body.push_str(&format!("quantick-{name} = {{ path = \"../{name}\" }}\n"));
    }
    body
}

fn lines(findings: &[Finding]) -> String {
    findings
        .iter()
        .map(|f| f.line.as_str())
        .collect::<Vec<_>>()
        .join("\n")
}

/// `engine` has two consumers; `feed` has one; `ui-egui` and `backtest` are
/// leaves with none.
fn graph() -> Vec<(&'static str, String)> {
    vec![
        ("ui-egui", uses(&["engine", "feed"])),
        ("backtest", uses(&["engine"])),
        ("engine", String::new()),
        ("feed", uses(&["engine"])),
    ]
}

#[test]
fn a_crate_with_one_consumer_and_no_exemption_fails() {
    let crates = graph();
    let root = workspace(&crates, "");
    let found = lines(&check(root.path()));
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
    let crates = graph();
    let root = workspace(&crates, "# note\nfeed the venue host\n");
    assert!(check(root.path()).is_empty(), "{:?}", check(root.path()));
}

#[test]
fn an_exemption_without_a_reason_permits_nothing() {
    let crates = graph();
    let root = workspace(&crates, "feed\n");
    let found = lines(&check(root.path()));
    assert!(found.contains(":1: exempts feed with no reason"), "{found}");
    assert!(found.contains("crates/feed: its only consumer"), "{found}");
}

#[test]
fn a_duplicate_exemption_is_a_finding() {
    let crates = graph();
    let root = workspace(&crates, "feed a\nfeed b\n");
    let found = lines(&check(root.path()));
    assert!(found.contains("already exempt on line 1"), "{found}");
}

/// Teeth the other way: an exemption the graph no longer needs.
#[test]
fn an_exemption_for_a_crate_that_gained_a_consumer_is_stale() {
    let mut crates = graph();
    crates[1].1 = uses(&["engine", "feed"]);
    let root = workspace(&crates, "feed the venue host\n");
    let found = lines(&check(root.path()));
    assert!(
        found.contains("feed has 2 consumers — delete the line"),
        "{found}"
    );
}

#[test]
fn an_exemption_for_a_missing_crate_is_stale() {
    let crates = graph();
    let root = workspace(&crates, "feed a\ngone b\n");
    let found = lines(&check(root.path()));
    assert!(
        found.contains("gone is not a crate under crates/"),
        "{found}"
    );
}

/// A test linking a crate is not a consumer: the dev-dependency cannot
/// buy the second consumer.
#[test]
fn a_dev_dependency_is_not_a_consumer() {
    let mut crates = graph();
    crates[1].1 = format!(
        "{}\n[dev-dependencies]\nquantick-feed = {{ path = \"../feed\" }}\n",
        uses(&["engine"])
    );
    let root = workspace(&crates, "");
    let found = lines(&check(root.path()));
    assert!(
        found.contains("crates/feed: its only consumer is `ui-egui`"),
        "{found}"
    );
}

#[test]
fn a_target_specific_dependency_is_a_consumer() {
    let mut crates = graph();
    crates[1].1 = format!(
        "{}\n[target.'cfg(windows)'.dependencies]\nquantick-feed = {{ path = \"../feed\" }}\n",
        uses(&["engine"])
    );
    let root = workspace(&crates, "");
    assert!(check(root.path()).is_empty(), "{:?}", check(root.path()));
}

#[test]
fn manifests_and_the_exemptions_are_in_scope_at_edit_time() {
    let crates = graph();
    let root = workspace(&crates, "");
    assert!(!check_file(root.path(), "crates/ui-egui/Cargo.toml").is_empty());
    assert!(!check_file(root.path(), EXEMPTIONS_FILE).is_empty());
    assert!(check_file(root.path(), "crates/ui-egui/src/lib.rs").is_empty());
}
