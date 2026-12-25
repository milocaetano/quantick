use super::*;
use crate::scratch_dir::ScratchDir;
use std::fs;

/// One of each old token, and one more of each that must not count.
const HANDLERS: &str = "\
//! `lent_host!` in a doc comment, and `trait NotAHost` too.
lent_host! {
    pub trait PaperHost {
        fn paper(&mut self) -> Box<dyn PaperOwner + '_>;
    }
}
pub trait Host {}
use crate::call::{register_typed, run_typed};
pub fn register(registry: &mut Registry) {
    registry.register(descriptor(), handler);
    register_typed::<Input, Output, _, _>(registry, &SPEC, run);
    registry
        .register_resolved(descriptor(), handler);
    let text = \".register(\";
}
#[cfg(test)]
mod tests {
    trait FakeHost {}
}
";

const CALL: &str = "pub fn dock(registry: &mut Registry) { registry.register(d, h); }\n";

const LEND: &str =
    "macro_rules! lent_host {\n    () => { $crate::lend::lent_host!(@from []); };\n}\n";

const ALERTS: &str = "\
//! The alerts family: never `mutation!` or `HomeTabHost` again.
pub fn register(registry: &mut Registry) { dock::<Open>(registry); }
";

/// A file excepted from the descriptor ban, holding one.
const READS: &str = "fn read() { spec_descriptor::<Input, Output>(&SPEC); }\n";

/// The file excepted from the hand's ban, calling it.
const HAND: &str = "fn invoke(&mut self) { self.control_action(id, 1, Human, input); }\n";

const COMMAND: &str = "\
pub enum UiCommand {
    /// One window act, with a comma, in its doc.
    Window(WindowAct),
    #[cfg(feature = \"x\")]
    Probe { from: usize, to: usize },
    Toast(Map<String, u8>),
}
pub enum Other { A, B }
";

const LATE: &str = "\
fn take(effect: HostEffect) {
    match effect {
        HostEffect::Toast(toast) if ready => {}
        crate::HostEffect::Alerts(alerts) => {}
        _ => {}
    }
    if let HostEffect::Rail(effects) = effect {}
}
";

/// A scratch workspace holding the fixture sources and `baseline` as the
/// `[docking]` section.
fn tree(baseline: &str) -> ScratchDir {
    let root = ScratchDir::new("docking");
    let files = [
        ("crates/control-handlers/src/lib.rs", HANDLERS),
        ("crates/control-handlers/src/call.rs", CALL),
        ("crates/control-handlers/src/lend.rs", LEND),
        ("crates/control-handlers/src/alerts.rs", ALERTS),
        ("crates/control-handlers/src/observer/reads.rs", READS),
        ("crates/control-handlers/src/pane_menu.rs", READS),
        ("crates/ui-egui/src/app/control_host/mod.rs", HAND),
        ("crates/ui-model/src/command.rs", COMMAND),
        ("crates/ui-model/src/late_effects.rs", LATE),
    ];
    for (path, source) in files {
        let path = root.join(path);
        fs::create_dir_all(path.parent().unwrap()).expect("source dir is creatable");
        fs::write(path, source).expect("source is writable");
    }
    fs::create_dir_all(root.join("crates/guards")).expect("guards dir is creatable");
    crate::guard_manifest::write_section(root.path(), BASELINE_FILE, POLICY.section, baseline)
        .expect("baseline is writable");
    root
}

/// The counts the fixture holds, as a baseline.
const EXACT: &str = "!budget 10\nlent_host 1\nhost_trait 1\nui_command_variant 3\n\
    handler_registration 3\nhost_effect_arm 2\n";

#[test]
fn each_token_is_counted_in_its_tree_and_nowhere_else() {
    let root = tree(EXACT);
    let counts = inventory(root.path()).expect("the fixture is readable");
    let expected = [
        ("lent_host", 1),
        ("host_trait", 1),
        ("ui_command_variant", 3),
        ("handler_registration", 3),
        ("host_effect_arm", 2),
    ];
    let expected: Vec<(String, usize)> = expected
        .iter()
        .map(|(label, count)| ((*label).to_owned(), *count))
        .collect();
    assert_eq!(counts, expected);
    assert_eq!(measured(root.path()), Ok(10));
    let findings = rationed(root.path());
    assert!(findings.is_empty(), "{findings:?}");
}

/// Each target-shape line is free once, in its own file; a second copy, a
/// changed line and the same line in another file are each counted.
#[test]
fn a_target_shape_line_is_free_once_and_only_in_its_file() {
    for shape in TARGET_SHAPE {
        let counted = |file: &str, source: &str| {
            let root = ScratchDir::new("docking-target");
            plant(&root, file, source);
            let counts = inventory(root.path()).expect("the fixture is readable");
            let found = counts.iter().find(|(label, _)| label == shape.label);
            found.expect("the label is a counted token").1
        };
        let TargetShape { file, code, .. } = shape;
        let elsewhere = "crates/control-handlers/src/brand_new.rs";
        let another = "trait NewHost {}\nHostEffect::New(ask) => {}\n";
        let changed = code.replace("call", "ask").replace("{}", "{ fn new(); }");
        for (case, at, source, expected) in [
            ("the line itself", file, code.to_owned(), 0),
            ("a second copy", file, format!("{code}\n{code}\n"), 1),
            ("a new one beside it", file, format!("{code}\n{another}"), 1),
            ("the line changed", file, changed, 1),
            (
                "in a comment, beside a new one",
                file,
                format!("// {code}\n{another}"),
                1,
            ),
            ("in another file", elsewhere, code.to_owned(), 1),
        ] {
            assert_eq!(counted(at, &source), expected, "{}: {case}", shape.label);
        }
    }
}

#[test]
fn a_count_past_its_ceiling_fails() {
    let root = tree(EXACT);
    let grown = format!("{HANDLERS}pub trait ReplayHost {{}}\n");
    fs::write(root.join("crates/control-handlers/src/lib.rs"), grown).unwrap();
    let found = crate::lines(&check(root.path()));
    assert!(
        found.contains("host_trait: 2 old docking tokens, ceiling 1 (+1)"),
        "{found}"
    );
}

#[test]
fn a_count_that_fell_asks_for_its_ceiling_to_follow_and_tighten_writes_it() {
    let root = tree(EXACT);
    fs::write(
        root.join("crates/ui-model/src/late_effects.rs"),
        "fn take() {}\n",
    )
    .unwrap();
    let found = crate::lines(&check(root.path()));
    assert!(
        found.contains("host_effect_arm: down to 0 from 2"),
        "{found}"
    );
    tighten(root.path()).expect("tighten runs");
    let findings = rationed(root.path());
    assert!(findings.is_empty(), "{findings:?}");
}

#[test]
fn a_token_without_an_entry_and_an_entry_without_a_token_are_findings() {
    let root = tree(
        "!budget 10\nlent_host 1\nhost_trait 1\nui_command_variant 3\nhandler_registration 3\nretired_thing 2\n",
    );
    let found = crate::lines(&check(root.path()));
    assert!(
        found.contains("host_effect_arm: 2 old docking tokens, over the 0 threshold"),
        "{found}"
    );
    assert!(
        found.contains("retired_thing: in the baseline but no longer scanned"),
        "{found}"
    );
}

/// The fixture with every finished and retired token taken out: no ban broken.
fn clean() -> ScratchDir {
    let root = tree(EXACT);
    plant(&root, "crates/control-handlers/src/lib.rs", ALERTS);
    plant(&root, "crates/control-handlers/src/lend.rs", "");
    plant(&root, "crates/ui-model/src/command.rs", "");
    let findings = banned(root.path());
    assert!(findings.is_empty(), "{findings:?}");
    root
}

/// Write `source` at `path`, making its folder.
fn plant(root: &ScratchDir, path: &str, source: &str) {
    let file = root.join(path);
    fs::create_dir_all(file.parent().unwrap()).unwrap();
    fs::write(file, source).unwrap();
}

#[test]
fn a_new_handler_file_no_list_names_is_refused_every_old_token() {
    let root = clean();
    let fresh = "crates/control-handlers/src/brand_new.rs";
    let scoped = SCOPED.iter().filter(|ban| fresh.starts_with(ban.under));
    for token in RETIRED.iter().copied().chain(scoped.map(|ban| ban.token)) {
        plant(&root, fresh, &format!("{ALERTS}fn old() {{ {token} }}\n"));
        let found = crate::lines(&banned(root.path()));
        let refused = format!("brand_new.rs: 1 `{token}`");
        assert!(found.contains(&refused), "{token} passed: {found}");
    }
    plant(
        &root,
        fresh,
        "fn old() { registry.register(descriptor(), handler); }\n",
    );
    let found = crate::lines(&banned(root.path()));
    assert!(
        found.contains("brand_new.rs: 1 handler_registration"),
        "{found}"
    );
}

#[test]
fn a_retired_token_is_refused_in_a_test_file_and_not_in_a_comment() {
    let root = clean();
    let test = "crates/ui-egui/src/app/tests/menu_tests.rs";
    let comment = "// UiCommand::OpenAlerts in a comment is fine.\n";
    plant(&root, test, comment);
    assert!(banned(root.path()).is_empty());
    plant(
        &root,
        test,
        &format!("{comment}fn t() {{ open(UiCommand::OpenAlerts); }}\n"),
    );
    let findings = banned(root.path());
    let found = crate::lines(&findings);
    assert!(
        found.contains("menu_tests.rs: 1 `UiCommand::OpenAlerts`, a retired way of docking"),
        "{found}"
    );
    assert_eq!(findings[0].remedy, RETIRED_REMEDY);
}

#[test]
fn the_macro_of_a_retired_host_is_refused_however_it_is_invoked() {
    let root = clean();
    for invoked in ["lent_host!(A);", "lent_host![A];", "lent_host! { A }"] {
        plant(&root, "crates/session/src/lib.rs", invoked);
        let found = crate::lines(&banned(root.path()));
        assert!(found.contains("1 `lent_host!`"), "{invoked}: {found}");
    }
}

/// A scoped ban holds in its folder's production code: not in its tests, in a
/// comment, in a longer name, or in another folder.
#[test]
fn a_scoped_ban_holds_in_production_code_under_its_folder() {
    let root = clean();
    for ban in SCOPED {
        let held = format!("fn f() {{ x {} y) }}\n", ban.token);
        let fresh = format!("{}fresh.rs", ban.under);
        plant(&root, &fresh, &held);
        let findings = check_file(root.path(), &fresh);
        let line = format!("  {fresh}: 1 `{}`, refused under {}", ban.token, ban.under);
        assert!(
            (findings.iter()).any(|found| found.line == line && found.remedy == ban.remedy),
            "{findings:?}"
        );
        plant(&root, &fresh, &format!("// {held}"));
        plant(&root, &format!("{}fresh_tests.rs", ban.under), &held);
        plant(&root, "crates/session/src/lib.rs", &held);
        let findings = banned(root.path());
        assert!(findings.is_empty(), "{findings:?}");
    }
}

/// Each excepted file may hold its token, and is a finding once it is gone.
#[test]
fn an_exception_covers_its_file_and_does_not_outlive_it() {
    for ban in SCOPED {
        for file in ban.except {
            assert!(file.starts_with(ban.under), "{file}");
            let root = clean();
            plant(&root, file, &format!("fn f() {{ x {} y) }}\n", ban.token));
            let findings = banned(root.path());
            assert!(findings.is_empty(), "{findings:?}");
            fs::remove_file(root.join(file)).unwrap();
            let found = crate::lines(&check(root.path()));
            let gone = format!(
                "{file}: gone, and still excepted from the `{}` ban",
                ban.token
            );
            assert!(found.contains(&gone), "{found}");
        }
    }
}

/// A finished way is refused in every file, trade's included, whatever is
/// recorded.
#[test]
fn a_finished_way_is_refused_in_every_file_whatever_the_ceiling() {
    let root = clean();
    let write = |path: &str, source: &str| plant(&root, path, source);

    let lent = "lent_host! {\n    pub trait AlarmHost {}\n}\n";
    write("crates/control-handlers/src/trade.rs", lent);
    write("crates/control-handlers/src/lib.rs", HANDLERS);
    write("crates/ui-model/src/command.rs", COMMAND);
    let found = crate::lines(&banned(root.path()));
    for line in [
        "trade.rs: 1 lent_host, a finished way of docking",
        "lib.rs: 1 lent_host, a finished way of docking",
        "lib.rs: 3 handler_registration, a finished way of docking",
        "command.rs: 3 ui_command_variant, a finished way of docking",
    ] {
        assert!(found.contains(line), "{line} missing from {found}");
    }
    assert!(
        !found.contains("control-handlers/src/call.rs"),
        "the one erasure every call docks through registers: {found}"
    );
    let asked = crate::lines(&check_file(
        root.path(),
        "crates/control-handlers/src/lib.rs",
    ));
    assert!(asked.contains("a finished way of docking"), "{asked}");
}

/// Every registration door is refused in a handler file, the resolved ones
/// among them, and a bare import of one is not a call.
#[test]
fn every_registration_door_is_refused_in_a_handler_file() {
    let root = tree(EXACT);
    let handler = "crates/control-handlers/src/lib.rs";
    for door in [
        "registry.register(",
        "registry.register_resolved(",
        "register_typed::<Input, Output>(",
        "register_typed_outside_replay(",
    ] {
        let source = format!("pub fn add() {{\n    {door}spec, run);\n}}\n");
        fs::write(root.join(handler), source).unwrap();
        let found = crate::lines(&check_file(root.path(), handler));
        let refused = "1 handler_registration, a finished way of docking";
        assert!(found.contains(refused), "{door} passed: {found}");
    }
    let import = "use crate::call::register_resolved;\n";
    fs::write(root.join(handler), import).unwrap();
    let found = crate::lines(&check_file(root.path(), handler));
    assert!(!found.contains("a finished way of docking"), "{found}");
}

/// Each finished way names a counted token, and a file under its tree.
#[test]
fn every_finished_way_is_a_counted_token() {
    for way in FINISHED {
        assert!(TOKENS.iter().any(|token| token.label == way), "{way}");
    }
}

#[test]
fn the_edit_time_check_names_the_bans_of_the_file_it_was_asked_about() {
    let root = tree(EXACT);
    let relapsed = format!("{ALERTS}lent_host! {{ pub trait AlertsHost {{}} }}\n");
    fs::write(root.join("crates/control-handlers/src/alerts.rs"), relapsed).unwrap();
    let asked = crate::lines(&check_file(
        root.path(),
        "crates/control-handlers/src/alerts.rs",
    ));
    assert!(
        asked.contains("alerts.rs: 1 `lent_host!`, a retired way of docking"),
        "{asked}"
    );
    assert!(
        asked.contains("lent_host: 2 old docking tokens, ceiling 1"),
        "{asked}"
    );
    let elsewhere = crate::lines(&check_file(root.path(), "crates/ui-model/src/command.rs"));
    assert!(!elsewhere.contains("alerts.rs"), "{elsewhere}");
    assert!(check_file(root.path(), "docs/README.md").is_empty());
}

#[test]
fn an_unreadable_tree_is_unmeasured_not_zero() {
    let root = ScratchDir::new("docking-missing");
    assert!(measured(root.path()).is_err());
}

#[test]
fn a_baseline_line_that_is_not_data_is_named() {
    let root = tree("!budget 9\nlent_host many\n");
    let findings = check(root.path());
    assert!(
        findings.iter().any(|f| f.remedy == BASELINE_REMEDY),
        "{findings:?}"
    );
}
