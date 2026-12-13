use super::*;

#[test]
fn the_committed_inventory_matches_the_registered_capabilities() {
    let findings = check(&workspace_root());
    assert!(
        findings.is_empty(),
        "the generated capability inventory has drifted from the registry:\n{}",
        findings
            .iter()
            .map(|finding| finding.line.as_str())
            .collect::<Vec<_>>()
            .join("\n")
    );
}

/// The behaviour matrix names only capabilities the inventory carries.
///
/// The same `check` call as the test above, said separately because the
/// two failures send the reader to different files.
#[test]
fn the_behaviour_matrix_names_only_registered_capabilities() {
    let findings: Vec<String> = check(&workspace_root())
        .iter()
        .filter(|finding| finding.line.starts_with(MATRIX_PATH))
        .map(|finding| finding.line.clone())
        .collect();
    assert!(
        findings.is_empty(),
        "the UI behaviour matrix names a capability the inventory does not:\n{}",
        findings.join("\n")
    );
}

/// The capability column is read, and the exclusion rows are not mistaken
/// for it. Without this the em dash of an excluded row would be reported
/// as a capability nothing registers, which is every excluded row at once.
#[test]
fn only_the_capability_column_of_a_behaviour_row_is_read() {
    let matrix = "| Behaviour | What it does | Reach | Capability | Exclusion |\n\
                      | --- | --- | --- | --- | --- |\n\
                      | `layout.tab.create` | Add a tab | strip | `layout.tab.create` | — |\n\
                      | `app.exit` | Close it | File menu | — | `authority` — a ceiling |\n\
                      | `layout.context.collapse` | Fold | Ctrl+0 | \
                      `layout.pane.collapse`, `layout.pane.expand` | — |\n";
    let named = matrix_capabilities(matrix);
    assert_eq!(
        named.into_iter().collect::<Vec<_>>(),
        vec![
            "layout.pane.collapse".to_owned(),
            "layout.pane.expand".to_owned(),
            "layout.tab.create".to_owned(),
        ]
    );
}

#[test]
fn a_capability_constant_is_recognised_by_its_suffix_alone() {
    assert_eq!(
        capability_constant("const PLACE_CAPABILITY_ID: &str = \"trade.order.place\";"),
        Some("trade.order.place".to_owned())
    );
    assert_eq!(
        capability_constant("pub(crate) const READ_CAPABILITY_ID: &str = \"evidence.read\";"),
        Some("evidence.read".to_owned())
    );
}

#[test]
fn every_tree_that_declares_capabilities_is_scanned() {
    let declared = declared_capabilities(&workspace_root());
    assert!(declared["annotate.fixed_range_profile.create"].starts_with(ANNOTATION_CONTRACT));
    assert!(declared["attention.mark.create"].starts_with(CONTROL_WIRE_DIR));
    assert!(declared["feed.reconnect"].starts_with(CONTROL_WIRE_DIR));
    assert!(declared["events.read"].starts_with(CONTROL_HOST_DIR));
    assert!(!declared.contains_key("annotate.created"));
}

/// The six suffixes that also name dotted lowercase strings in the control
/// directory, each of which the guard must ignore. This is the test that
/// stops the guard from reporting an event kind as a missing capability.
#[test]
fn the_neighbouring_constant_kinds_are_not_capabilities() {
    for line in [
        "const PLACE_EVENT_KIND: &str = \"trade.order.placed\";",
        "const TAPE_SCOPE_ID: &str = \"orderflow.tape\";",
        "const EVENTS_PERMISSION_ID: &str = \"observe.events\";",
        "const FEED_CHIP_CONTROL_ID: &str = \"feed_status.chip\";",
        "const RECOVER_EFFECT_ID: &str = \"cockpit.recover\";",
        "const TOOLBAR_LAYERS_OWNER_ID: &str = \"toolbar.layers\";",
    ] {
        assert_eq!(capability_constant(line), None, "{line}");
    }
}

/// A capability identifier may carry a digit, and dropping one is worse
/// than reporting it wrongly: `is_capability_id` is applied to *both* the
/// documented and the declared side, so a name it rejects vanishes from
/// each and the two then compare equal. Real drift on `orderflow.l2.read`
/// — `orderflow.l2` is already a registered scope — would have passed this
/// guard in silence.
#[test]
fn an_identifier_with_a_digit_is_still_an_identifier() {
    assert!(is_capability_id("orderflow.l2.read"));
    assert_eq!(
        capability_constant("const L2_CAPABILITY_ID: &str = \"orderflow.l2.read\";"),
        Some("orderflow.l2.read".to_owned())
    );
}

/// A hook read but declared nowhere is the defect the whole guard exists
/// for, and the first version of it could not see the case at all: it
/// compared declarations against prose, so a brand-new read appeared in
/// neither set and both comparisons stayed silent.
#[test]
fn a_read_that_declares_nothing_is_visible_to_the_scan() {
    assert!(
        literal_hook_names("    std::env::var(\"QUANTICK_NEW\").ok()").contains("QUANTICK_NEW")
    );
    assert!(
        literal_hook_names("const SETTINGS_ENV: &str = \"QUANTICK_VIA_CONST\";")
            .contains("QUANTICK_VIA_CONST")
    );
}

#[test]
fn captured_reads_in_a_headless_scenario_are_checked_against_declarations() {
    let root = crate::scratch_dir::ScratchDir::new("headless-hook");
    let folder = root.join("crates/ui-model/src");
    std::fs::create_dir_all(&folder).unwrap();
    std::fs::write(
        folder.join("scenario.rs"),
        r#"fn launch() { read("QUANTICK_NEW"); }"#,
    )
    .unwrap();
    assert!(read_hooks(&root).contains_key("QUANTICK_NEW"));
    assert!(!declared_hooks(&root).contains_key("QUANTICK_NEW"));
}

/// The bare prefix is what the diagnostic filters on, not a hook.
#[test]
fn the_bare_prefix_is_not_a_hook_name() {
    assert!(literal_hook_names("name.starts_with(\"QUANTICK_\")").is_empty());
}

/// A name in a comment is documentation, not a read.
#[test]
fn a_name_in_a_comment_is_not_a_read() {
    assert!(literal_hook_names("// pair with QUANTICK_BOOK_AUTOSTART").is_empty());
    assert!(literal_hook_names("let x = 1; // see \"QUANTICK_MENTIONED\"").is_empty());
}

/// Test modules are skipped whole: three `QUANTICK_*` live in them and are
/// not launch hooks.
#[test]
fn a_cfg_test_module_is_not_production() {
    let source = "fn real() {}
#[cfg(test)]
mod tests {
    const X: &str = \"QUANTICK_FIXTURE\";
}
";
    let lines: Vec<&str> = production_lines(source)
        .into_iter()
        .map(|(_, l)| l)
        .collect();
    assert!(lines.iter().any(|l| l.contains("fn real")));
    assert!(!lines.iter().any(|l| l.contains("QUANTICK_FIXTURE")));
}

/// A brace-less `#[cfg(test)]` item ends at its own semicolon.
///
/// `crates/ui-egui/src/app.rs` ends with a bare `#[cfg(test)] mod tests;`.
/// Treating that as the opening of a block left the skip latched on for
/// the rest of the file, so every read below it escaped the scan — silently,
/// which is the only kind of guard failure that matters.
#[test]
fn a_brace_less_cfg_test_item_does_not_swallow_the_rest_of_the_file() {
    let source = "#[cfg(test)]
mod tests;

fn after() -> bool {
    std::env::var(\"QUANTICK_BELOW_THE_ATTRIBUTE\").is_ok()
}
";
    let seen: Vec<&str> = production_lines(source)
        .into_iter()
        .map(|(_, l)| l)
        .collect();
    assert!(
        seen.iter()
            .any(|l| l.contains("QUANTICK_BELOW_THE_ATTRIBUTE")),
        "a read below a brace-less #[cfg(test)] item must still be scanned"
    );
    assert!(!seen.iter().any(|l| l.contains("mod tests;")));
}

/// A braced test module is still skipped whole.
#[test]
fn a_braced_cfg_test_module_is_still_skipped() {
    let source = "fn real() {}

#[cfg(test)]
mod tests {
    const X: &str = \"QUANTICK_FIXTURE\";
}

fn also_real() -> bool {
    std::env::var(\"QUANTICK_AFTER_THE_MODULE\").is_ok()
}
";
    let seen: Vec<&str> = production_lines(source)
        .into_iter()
        .map(|(_, l)| l)
        .collect();
    assert!(!seen.iter().any(|l| l.contains("QUANTICK_FIXTURE")));
    assert!(seen.iter().any(|l| l.contains("QUANTICK_AFTER_THE_MODULE")));
}

/// The two directories `crates/ui-egui` keeps whole test modules in.
#[test]
fn test_sources_are_recognised_by_path() {
    assert!(is_test_source(
        "crates/ui-egui/src/app/tests/control_plane_tests.rs"
    ));
    assert!(is_test_source("crates/ui-egui/src/app/drawings_tests.rs"));
    assert!(is_test_source("crates/ui-egui/src/hooks/tests.rs"));
    assert!(!is_test_source("crates/ui-egui/src/frvp.rs"));
}

#[test]
fn a_row_is_read_out_of_the_generated_table() {
    let document = "\
| Capability | Version | Module | Read-only | Permissions |
| --- | --- | --- | --- | --- |
| `trade.order.place` | 1 | `trade` | no | `trade` |
";
    let documented = documented_capabilities(document);
    assert_eq!(documented.len(), 1);
    assert!(documented.contains_key("trade.order.place"));
    assert_eq!(documented_rows(document), [(3, "trade.order.place", "1")]);
}

/// The header row must not be mistaken for a capability. It is the one
/// line of the table that starts with `|` and carries no backticked id.
#[test]
fn the_table_header_is_not_a_capability() {
    assert!(documented_capabilities("| Capability | Version |\n").is_empty());
}
