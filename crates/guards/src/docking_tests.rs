use super::*;
use crate::scratch_dir::ScratchDir;
use std::fs;

/// One of each old token, one more of each that must not count, and a
/// converted alerts family holding none.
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
        .register_outside_replay(descriptor(), handler);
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
//! The alerts family: never `mutation!` again.
pub fn register(registry: &mut Registry) { dock::<Open>(registry); }
";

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
        ("crates/control-handlers/src/notify.rs", ALERTS),
        ("crates/control-handlers/src/widgets.rs", ALERTS),
        ("crates/control-handlers/src/drawing_magnet.rs", ALERTS),
        ("crates/control-handlers/src/desk.rs", ALERTS),
        ("crates/control-handlers/src/deal_recording.rs", ALERTS),
        ("crates/control-handlers/src/orderflow_settings.rs", ALERTS),
        ("crates/control-handlers/src/appearance.rs", ALERTS),
        ("crates/control-handlers/src/window_act.rs", ALERTS),
        ("crates/control-handlers/src/window_surface.rs", ALERTS),
        ("crates/control-handlers/src/canvas.rs", ALERTS),
        ("crates/control-handlers/src/canvas/owner.rs", ALERTS),
        ("crates/control-handlers/src/strategy_describe.rs", ALERTS),
        ("crates/control-handlers/src/strategy_desk.rs", ALERTS),
        ("crates/control-handlers/src/bubble_preset.rs", ALERTS),
        ("crates/control-handlers/src/bubble_save.rs", ALERTS),
        ("crates/control-handlers/src/bubble_scale.rs", ALERTS),
        ("crates/control-handlers/src/heatmap_look_set.rs", ALERTS),
        ("crates/control-handlers/src/opening_scale.rs", ALERTS),
        ("crates/control-handlers/src/price_axis.rs", ALERTS),
        ("crates/control-handlers/src/time_axis.rs", ALERTS),
        ("crates/control-handlers/src/tape_fold.rs", ALERTS),
        ("crates/control-handlers/src/tape_market_fold.rs", ALERTS),
        ("crates/control-handlers/src/tape_view_set.rs", ALERTS),
        ("crates/control-handlers/src/home_tab.rs", ALERTS),
        ("crates/control-handlers/src/drawing_position.rs", ALERTS),
        ("crates/control-handlers/src/native_window.rs", ALERTS),
        ("crates/control-handlers/src/drawing_object.rs", ALERTS),
        ("crates/ui-model/src/command.rs", COMMAND),
        ("crates/ui-model/src/late_effects.rs", LATE),
    ];
    // Every other converted family's file, holding nothing.
    let converted = CONVERTED.iter().flat_map(|family| family.files.iter());
    let others = converted.filter(|file| !files.iter().any(|(path, _)| path == *file));
    for (path, source) in files.into_iter().chain(others.map(|file| (*file, ""))) {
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

#[test]
fn a_converted_family_refuses_its_old_tokens_in_its_files() {
    let root = tree(EXACT);
    let relapsed = format!("{ALERTS}mutation!(pause, PAUSE);\n");
    fs::write(root.join("crates/control-handlers/src/alerts.rs"), relapsed).unwrap();
    let found = crate::lines(&check(root.path()));
    assert!(
        found.contains("alerts.rs: 1 `mutation!` in the converted alerts family"),
        "{found}"
    );
}

#[test]
fn a_retired_token_is_refused_anywhere_tests_included() {
    let root = tree(EXACT);
    let test = root.join("crates/ui-egui/src/app/tests/menu_tests.rs");
    fs::create_dir_all(test.parent().unwrap()).unwrap();
    let source =
        "// UiCommand::OpenAlerts in a comment is fine.\nfn t() { open(UiCommand::OpenAlerts); }\n";
    fs::write(&test, source).unwrap();
    let found = crate::lines(&check(root.path()));
    assert!(
        found.contains("menu_tests.rs: 1 `UiCommand::OpenAlerts`, retired with the alerts family"),
        "{found}"
    );
}

#[test]
fn the_converted_handler_families_refuse_a_hand_registration() {
    let root = tree(EXACT);
    for family in [
        "notify",
        "widgets",
        "drawing_magnet",
        "desk",
        "orderflow_settings",
        "appearance",
        "window_surface",
        "canvas",
        "chart_settings",
        "annotate",
        "attention",
        "replay",
        "strategy_describe",
        "strategy_desk",
        "bubble_preset",
        "bubble_save",
        "bubble_scale",
        "heatmap_look_set",
        "opening_scale",
        "price_axis",
        "time_axis",
        "tape_fold",
        "tape_market_fold",
        "tape_view_set",
        "home_tab",
        "drawing_position",
        "native_window",
        "drawing_object",
        "market_switch",
        "contract_roll",
        "recovery",
    ] {
        let file = root.join(format!("crates/control-handlers/src/{family}.rs"));
        let relapsed = format!("{ALERTS}registry.register(descriptor(), handler);\n");
        fs::write(file, relapsed).unwrap();
        let found = crate::lines(&check(root.path()));
        assert!(
            found.contains(&format!("1 `.register(` in the converted {family} family")),
            "{found}"
        );
    }
}

/// Trade's own file may hold one lent host and the vocabulary one variant;
/// anywhere else, and one more even there, is refused whatever is recorded.
#[test]
fn a_finished_way_is_refused_outside_trades_own_file_whatever_the_ceiling() {
    let root = tree(EXACT);
    let lent = "lent_host! {\n    pub trait PaperHost {}\n}\n";
    let write = |path: &str, source: &str| fs::write(root.join(path), source).unwrap();
    let trade = "crates/control-handlers/src/trade.rs";
    write(trade, lent);
    write(
        "crates/ui-model/src/command.rs",
        "pub enum UiCommand { Trade(T) }\n",
    );
    write(
        "crates/control-handlers/src/lib.rs",
        "pub fn register() {}\n",
    );
    assert!(converted(root.path()).is_empty());

    write(trade, &lent.repeat(2));
    write("crates/control-handlers/src/lib.rs", HANDLERS);
    write("crates/ui-model/src/command.rs", COMMAND);
    let found = crate::lines(&converted(root.path()));
    for line in [
        "trade.rs: 2 lent_host, a finished way of docking (1 allowed here)",
        "lib.rs: 1 lent_host, a finished way of docking (0 allowed here)",
        "lib.rs: 3 handler_registration, a finished way of docking (0 allowed here)",
        "command.rs: 3 ui_command_variant, a finished way of docking (1 allowed here)",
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
        "registry.register_outside_replay(",
        "registry.register_resolved(",
        "registry.register_resolved_outside_replay(",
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
    for way in &FINISHED {
        let token = TOKENS.iter().find(|token| token.label == way.label);
        let token = token.expect("a counted token");
        assert!(
            way.except
                .is_none_or(|(file, _)| file.starts_with(token.under))
        );
    }
}

#[test]
fn a_converted_file_that_is_gone_is_a_finding() {
    let root = tree(EXACT);
    fs::remove_file(root.join("crates/control-handlers/src/alerts.rs")).unwrap();
    let found = crate::lines(&check(root.path()));
    assert!(
        found.contains("the alerts family's file is gone"),
        "{found}"
    );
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
        asked.contains("1 `lent_host!` in the converted alerts family"),
        "{asked}"
    );
    assert!(
        asked.contains("lent_host: 2 old docking tokens, ceiling 1"),
        "{asked}"
    );
    let elsewhere = crate::lines(&check_file(root.path(), "crates/ui-model/src/command.rs"));
    assert!(
        !elsewhere.contains("converted alerts family"),
        "{elsewhere}"
    );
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
