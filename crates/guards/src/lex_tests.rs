use super::*;

#[test]
fn test_files_are_tests_directories_and_sidecars() {
    assert!(is_test_file("crates/ui-egui/tests/flow.rs"));
    assert!(is_test_file("crates/ui-egui/src/pane/tests.rs"));
    assert!(is_test_file("crates/ui-egui/src/view_tests.rs"));
    assert!(is_test_file(
        "crates/ui-egui/src/app/tests/control_plane_tests.rs"
    ));
    assert!(is_test_file("crates/ui-egui/src/app/drawings_tests.rs"));
    assert!(is_test_file("crates/ui-egui/src/hooks/tests.rs"));
    assert!(is_test_file("crates/ui-egui/src/pane_tests/draw_tests.rs"));
    assert!(!is_test_file("crates/ui-egui/src/pane_tests/draw.rs"));
    assert!(!is_test_file("crates/ui-egui/src/frvp.rs"));
    assert!(!is_test_file("crates/ui-egui/src/testsuite.rs"));
}

/// A guard module named like a test sidecar would be skipped by the guards
/// that read production code only.
#[test]
fn no_shipped_guard_module_is_named_like_a_test_file() {
    let source = include_str!("lib.rs");
    let modules: Vec<String> = production_lines(source)
        .into_iter()
        .filter_map(|(_, line)| line.strip_suffix(';')?.split_once("mod "))
        .map(|(_, name)| format!("crates/guards/src/{name}.rs"))
        .collect();
    assert!(modules.contains(&"crates/guards/src/size.rs".to_owned()));
    let skipped: Vec<&String> = modules.iter().filter(|path| is_test_file(path)).collect();
    assert!(skipped.is_empty(), "{skipped:?}");
}

#[test]
fn a_test_field_or_argument_does_not_hide_what_follows_it() {
    let source = "\
pub struct Access {
    #[cfg(test)]
    observed: usize,
}
fn after_field() {}
fn build() {
    launch(
        #[cfg(test)]
        toolrail,
    );
}
fn after_argument() {}
#[cfg(test)]
mod tests { fn hidden() {} }
";
    let production = String::from_utf8(production(source)).unwrap();
    assert!(production.contains("fn after_field"));
    assert!(production.contains("fn after_argument"));
    assert!(production.contains("observed"));
    assert!(!production.contains("hidden"));
}

#[test]
fn production_lines_keep_the_text_and_number_of_every_line_outside_a_test_item() {
    let source = "\
fn real() { read(\"KEPT\") } // as written
#[cfg(test)]
mod tests {
    const OPEN: &str = \"{\"; // }

    const X: &str = \"FIXTURE\";
}
#[cfg(test)] use a::b; fn beside() {}
struct Access {
    #[cfg(test)]
    observed: usize,
}
";
    let expected: Vec<(usize, &str)> = source
        .lines()
        .enumerate()
        .map(|(index, line)| (index + 1, line))
        .filter(|(number, _)| !(2..=7).contains(number))
        .collect();
    assert_eq!(production_lines(source), expected);
    let windows = source.replace('\n', "\r\n");
    assert_eq!(production_lines(&windows), expected);
}
