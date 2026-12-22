use super::*;
use crate::lex::production_lines;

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
    let (sources, _) = hook_sources(&root);
    assert!(read_hooks(&sources).contains_key("QUANTICK_NEW"));
    assert!(!declared_hooks(&sources).contains_key("QUANTICK_NEW"));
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

/// A brace in a fixture's string is not the module's. Counting it left the
/// skip on to the end of the file, over every read below the module.
#[test]
fn a_brace_in_a_test_string_does_not_hide_the_reads_below_it() {
    let source = "#[cfg(test)]
mod tests {
    const OPEN: &str = \"{\";
}

fn after() -> bool {
    std::env::var(\"QUANTICK_BELOW_THE_BRACE\").is_ok()
}
";
    let sources = [("crates/feed/src/probe.rs".to_owned(), source.to_owned())];
    assert!(read_hooks(&sources).contains_key("QUANTICK_BELOW_THE_BRACE"));
}
