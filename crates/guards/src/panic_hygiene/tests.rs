use std::fs;

use super::*;
use crate::scratch_dir::ScratchDir;

#[test]
fn each_string_error_counts_once_and_panics_do_not() {
    let source = "\
fn f(x: Option<u8>) -> Result<u8, String> {
    let a = x.unwrap();
    if a == 0 { panic!(\"zero\") }
    todo!()
}
type Parsed = std::result::Result<Vec<(u8, u8)>, String>;
fn g() -> Result<Box<dyn Fn(u8) -> u8>, String> { unreachable!() }
";
    assert_eq!(sites_of(source), 3);
}

#[test]
fn look_alikes_are_not_counted() {
    let source = "\
fn f(x: Option<u8>) -> io::Result<u8> {
    let f: Result<String, Error> = parse();
    let g: Result<u8, StringError> = parse();
    let h = Result < x;
}
";
    assert_eq!(sites_of(source), 0);
}

#[test]
fn test_code_comments_and_strings_are_not_counted() {
    let source = "\
// Result<u8, String> in a comment
fn label() -> &'static str {
    \"Result<u8, String>\"
}
#[cfg(test)]
mod tests {
    fn f() -> Result<(), String> { Ok(()) }
}
";
    assert_eq!(sites_of(source), 0);
}

fn tree(files: &[(&str, &str)]) -> ScratchDir {
    let root = ScratchDir::new("panic-hygiene");
    for (path, source) in files {
        fs::create_dir_all(root.join(path).parent().unwrap()).unwrap();
        fs::write(root.join(path), source).unwrap();
    }
    root
}

const TWICE: &str = "fn f() -> Result<u8, String> { g::<Result<u8, String>>() }\n";
const ONCE: &str = "fn f() -> Result<u8, String> { Ok(1) }\n";

#[test]
fn tests_benches_and_dev_only_crates_are_not_counted() {
    let root = tree(&[
        ("crates/engine/src/bar.rs", "fn f() {}\n"),
        ("crates/engine/src/bar/tests.rs", TWICE),
        ("crates/engine/src/bar_tests.rs", TWICE),
        ("crates/engine/tests/golden.rs", TWICE),
        ("crates/engine/benches/push.rs", TWICE),
        ("crates/test-support/src/lib.rs", TWICE),
    ]);
    assert!(check(&root).is_empty());
    assert!(check_file(&root, "crates/test-support/src/lib.rs").is_empty());
}

#[test]
fn any_string_error_fails_naming_typed_errors() {
    let root = tree(&[("crates/engine/src/bar.rs", TWICE)]);
    let findings = check(&root);
    assert_eq!(
        crate::lines(&findings),
        "  crates/engine/src/bar.rs: 2 string errors, over the 0 cap (+2)"
    );
    assert!(findings[0].remedy.contains("typed error"));
    assert_eq!(check_file(&root, "crates/engine/src/bar.rs"), findings);
}

#[test]
fn a_test_support_module_is_dev_only_only_under_its_gate() {
    let gate = "#[cfg(any(test, feature = \"test-support\"))]";
    for (row, declaration, exempt) in [
        ("gated", format!("{gate}\nmod test_support;\n"), true),
        (
            "gated pub, doc between",
            format!("{gate}\n/// Helpers.\npub mod test_support;\n"),
            true,
        ),
        ("ungated", "pub mod test_support;\n".to_owned(), false),
        (
            "gate on another item",
            format!("{gate}\nmod other;\nmod test_support;\n"),
            false,
        ),
        (
            "gate only in a comment",
            format!("// {gate}\nmod test_support;\n"),
            false,
        ),
    ] {
        let root = tree(&[
            ("crates/engine/src/lib.rs", declaration.as_str()),
            ("crates/engine/src/bar.rs", declaration.as_str()),
            ("crates/engine/src/test_support/pane.rs", ONCE),
            ("crates/engine/src/bar/test_support.rs", TWICE),
        ]);
        let expected = if exempt { 0 } else { 2 };
        assert_eq!(check(&root).len(), expected, "{row}");
        let findings = check_file(&root, "crates/engine/src/bar/test_support.rs");
        assert_eq!(findings.is_empty(), exempt, "{row}");
    }
}

// --- inline test modules ---------------------------------------------------

#[test]
fn an_inline_test_module_body_counts_once_per_file() {
    let source =
        "fn f() {}\n#[cfg(test)]\nmod tests {\n    fn t() {}\n}\n#[cfg(test)]\nmod more {}\n";
    assert_eq!(bodies_in(source), 1);
    assert_eq!(
        bodies_in("#[cfg(test)]\n#[allow(dead_code)]\npub(crate) mod t { }\n"),
        1
    );
}

#[test]
fn a_sibling_file_declaration_is_not_counted() {
    assert_eq!(bodies_in("#[cfg(test)]\nmod parser_tests;\n"), 0);
}

#[test]
fn cfg_test_items_that_are_not_modules_are_not_counted() {
    let source = "\
#[cfg(test)]
fn helper() {}
#[cfg(test)]
use std::fmt;
#[cfg(test)]
impl Foo { fn t() {} }
#[cfg(not(test))]
mod real { }
";
    assert_eq!(bodies_in(source), 0);
}

#[test]
fn comments_and_strings_do_not_count() {
    let source = "// #[cfg(test)] mod t { }\nconst S: &str = \"#[cfg(test)] mod t { }\";\n";
    assert_eq!(bodies_in(source), 0);
}

#[test]
fn test_files_are_not_scanned() {
    assert!(scanned("crates/engine/src/bar.rs"));
    assert!(!scanned("crates/engine/src/bar_tests.rs"));
    assert!(!scanned("crates/engine/src/bar/tests.rs"));
    assert!(!scanned("crates/engine/tests/golden.rs"));
}

#[test]
fn an_inline_test_module_fails_even_in_a_dev_only_crate() {
    let inline = "fn f() {}\n#[cfg(test)]\nmod tests {}\n";
    let root = tree(&[("crates/test-support/src/lib.rs", inline)]);
    let findings = check(&root);
    assert_eq!(
        crate::lines(&findings),
        "  crates/test-support/src/lib.rs: 1 inline test modules, over the 0 cap (+1)"
    );
    assert_eq!(findings[0].remedy, TEST_MODULE_REMEDY);
    assert_eq!(
        check_file(&root, "crates/test-support/src/lib.rs"),
        findings
    );
}
