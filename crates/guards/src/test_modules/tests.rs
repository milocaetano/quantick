use super::*;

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
fn test_files_are_skipped() {
    assert!(counted("crates/engine/src/bar.rs"));
    assert!(!counted("crates/engine/src/bar_tests.rs"));
    assert!(!counted("crates/engine/src/bar/tests.rs"));
    assert!(!counted("crates/engine/tests/golden.rs"));
}
