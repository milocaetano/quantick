use super::*;
use crate::scratch_dir::ScratchDir;

/// Two host traits and two arms, beside one of each near miss.
const HELD: &str = "\
//! `trait DocHost`, `HostEffect::Doc => {}` and registry.register( in a comment.
pub trait PaperHost {}
macro_rules! host { ($t:tt) => { pub trait AllHost: $t {} }; }
pub trait Host {}
pub trait Hosted {}
fn take(effect: HostEffect) {
    match effect {
        HostEffect::Toast(toast) if ready => {}
        crate::HostEffect::Alerts(alerts) => {}
        _ => {}
    }
    if let HostEffect::Rail(effects) = effect {}
    let text = \"HostEffect::Text => .register(\";
}
#[cfg(test)]
mod tests {
    trait FakeHost {}
}
";

const FILE: &str = "crates/control-handlers/src/family.rs";

/// A scratch tree with `caps` as the `[docking]` section and `source` at `path`.
fn tree(caps: &str, path: &str, source: &str) -> ScratchDir {
    let root = ScratchDir::new("docking");
    fs::create_dir_all(root.join("crates/guards")).unwrap();
    let manifest = crate::guard_manifest::MANIFEST_FILE;
    crate::guard_manifest::write_section(root.path(), manifest, POLICY.section, caps).unwrap();
    let file = root.join(path);
    fs::create_dir_all(file.parent().unwrap()).unwrap();
    fs::write(file, source).unwrap();
    root
}

fn found(caps: &str, path: &str, source: &str) -> String {
    crate::lines(&check(tree(caps, path, source).path()))
}

#[test]
fn each_way_is_counted_in_its_folder() {
    for (path, traits, arms) in [
        (FILE, 2, 2),
        ("crates/ui-model/src/late.rs", 0, 2),
        ("crates/control-handlers/src/family_tests.rs", 0, 0),
    ] {
        let expected = vec![
            ("host_trait".to_owned(), traits),
            ("host_effect_arm".to_owned(), arms),
            ("quantick_app_field".to_owned(), 0),
        ];
        let root = tree("", path, HELD);
        assert_eq!(inventory(root.path()), Ok(expected), "{path}");
    }
}

#[test]
fn a_count_fails_above_its_cap_and_never_below() {
    for (caps, expected) in [
        ("host_trait 2\nhost_effect_arm 2\n", ""),
        ("host_trait 5\nhost_effect_arm 5\n", ""),
        (
            "host_trait 1\nhost_effect_arm 2\n",
            "host_trait: 2 uses, cap 1 (+1)",
        ),
        (
            "host_trait 2\nhost_effect_arm 1\n",
            "host_effect_arm: 2 uses, cap 1 (+1)",
        ),
        ("host_trait 2\n", "host_effect_arm: 2 uses, and no cap"),
    ] {
        let found = found(caps, FILE, HELD);
        assert_eq!(found.is_empty(), expected.is_empty(), "{caps}: {found}");
        assert!(found.contains(expected), "{caps}: {found}");
    }
}

#[test]
fn a_quantick_app_field_past_the_cap_is_refused() {
    const APP: &str = "crates/ui-egui/src/app.rs";
    let held = "\
pub struct QuantickAppLaunch { x: u8 }
fn f(app: QuantickApp) {}
pub struct QuantickApp {
    /// A doc: with a colon.
    pub(crate) runtime: crate::runtime::Owner<fn(at: u8) -> u8>,
    #[cfg(any(test, feature = \"x\"))]
    health: [u8; 2],
}
";
    let grown = held.replace("health:", "late: std::cell::Cell<bool>, health:");
    let caps = "quantick_app_field 2\n";
    let over = "quantick_app_field: 3 uses, cap 2 (+1)";
    let count = |path: &str, source: &str| {
        let caps = format!("host_trait 0\nhost_effect_arm 0\n{caps}");
        found(&caps, path, source)
    };
    assert_eq!(count(APP, held), "");
    assert!(count(APP, &grown).contains(over));
    assert_eq!(count("crates/session/src/lib.rs", &grown), "");
}

/// A renamed or moved struct would count zero and pass every cap.
#[test]
fn the_app_struct_is_still_where_the_count_looks() {
    let counts = inventory(crate::workspace_root().as_path()).unwrap();
    let fields = counts.iter().find(|(way, _)| way == "quantick_app_field");
    assert!(fields.is_some_and(|(_, fields)| *fields > 0), "{counts:?}");
}

/// A ban holds in its folder's production code: not in a comment, a longer
/// name, a test file, another folder, or a file it excepts.
#[test]
fn a_banned_token_is_refused_under_its_folder_only() {
    for ban in &BANNED {
        let held = format!("fn f() {{ x {} y) }}\n", ban.token);
        let fresh = format!("{}fresh.rs", ban.under);
        let line = format!("{fresh}: 1 `{}`, refused under {}", ban.token, ban.under);
        let refused = found("", &fresh, &held);
        assert!(refused.contains(&line), "{line} missing: {refused}");

        assert_eq!(found("", &fresh, &format!("// {held}")), "");
        let name = ban.token.trim_start_matches('.');
        let longer = ban.token.replace(name, &format!("x{name}"));
        assert_eq!(found("", &fresh, &format!("fn f() {{ {longer} }}\n")), "");
        let tests = format!("{}fresh_tests.rs", ban.under);
        for path in [tests.as_str(), "crates/session/src/lib.rs"] {
            assert_eq!(found("", path, &held), "", "{path}");
        }
        for path in ban.except {
            assert!(path.starts_with(ban.under), "{path}");
            assert_eq!(found("", path, &held), "", "{path}");
            let file = crate::workspace_root().join(path);
            assert!(file.is_file(), "{path} is gone: drop its exception");
        }
    }
}

#[test]
fn an_unreadable_tree_is_unmeasured_not_zero() {
    let root = ScratchDir::new("docking-missing");
    assert!(inventory(root.path()).is_err());
}

#[test]
fn a_section_line_that_is_not_data_is_named() {
    let findings = check(tree("host_trait many\n", FILE, "").path());
    assert!(
        findings.iter().any(|f| f.remedy == SECTION_REMEDY),
        "{findings:?}"
    );
}
