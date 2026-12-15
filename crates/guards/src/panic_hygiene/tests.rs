use std::fs;

use super::*;
use crate::scratch_dir::ScratchDir;

#[test]
fn each_panic_site_and_string_error_counts_once() {
    let source = "\
fn f(x: Option<u8>, y: Result<u8, E>) -> Result<u8, String> {
    let a = x.unwrap();
    let b = y.expect(\"present\");
    let c = x
        .unwrap ( );
    if a == 0 { panic!(\"zero\") }
    if b == 0 { unreachable!() }
    todo!();
    unimplemented!()
}
type Parsed = std::result::Result<Vec<(u8, u8)>, String>;
fn g() -> Result<Box<dyn Fn(u8) -> u8>, String> { todo !() }
";
    assert_eq!(sites_of(source), 11);
}

#[test]
fn look_alikes_are_not_counted() {
    let source = "\
fn f(x: Option<u8>) -> io::Result<u8> {
    let a = x.unwrap_or(0);
    let b = x.unwrap_or_default();
    let c = x.expect_err(e);
    let d = res.unwrap_err();
    let e = x.unwrap(fallback);
    let f: Result<String, Error> = parse();
    let g: Result<u8, StringError> = parse();
    assert!(a > 0, \"no panic!() here\");
    std::panic::catch_unwind(run);
    expect(a);
}
#[should_panic]
fn h() {}
";
    assert_eq!(sites_of(source), 0);
}

#[test]
fn test_code_comments_and_strings_are_not_counted() {
    let source = "\
// x.unwrap() in a comment
/// panic!(\"in a doc\")
fn label() -> &'static str {
    \"x.unwrap() Result<u8, String>\"
}
#[cfg(test)]
mod tests {
    fn f() -> Result<(), String> { None.unwrap(); panic!() }
}
";
    assert_eq!(sites_of(source), 0);
}

fn tree(files: &[(&str, &str)], baseline: &str) -> ScratchDir {
    let root = ScratchDir::new("panic-hygiene");
    for dir in [
        "crates/engine/src/bar",
        "crates/engine/tests",
        "crates/engine/benches",
        "crates/test-support/src",
        "crates/guards",
    ] {
        fs::create_dir_all(root.join(dir)).unwrap();
    }
    for (path, source) in files {
        fs::create_dir_all(root.join(path).parent().unwrap()).unwrap();
        fs::write(root.join(path), source).unwrap();
    }
    fs::write(root.join(BASELINE_FILE), baseline).unwrap();
    root
}

const TWICE: &str = "fn f(x: Option<u8>) { x.unwrap(); x.expect(\"y\"); }\n";
const ONCE: &str = "fn f(x: Option<u8>) { x.unwrap(); }\n";
const AT_TWO: &str = "!budget 2\ncrates/engine/src/bar.rs 2\n";

#[test]
fn tests_benches_and_dev_only_crates_are_not_counted() {
    let root = tree(
        &[
            ("crates/engine/src/bar.rs", TWICE),
            ("crates/engine/src/bar/tests.rs", TWICE),
            ("crates/engine/src/bar_tests.rs", TWICE),
            ("crates/engine/tests/golden.rs", TWICE),
            ("crates/engine/benches/push.rs", TWICE),
            ("crates/test-support/src/lib.rs", TWICE),
        ],
        AT_TWO,
    );
    assert_eq!(measured(&root).unwrap(), 2);
    assert!(check(&root).is_empty());
    assert!(check_file(&root, "crates/test-support/src/lib.rs").is_empty());
}

#[test]
fn a_file_gaining_a_site_fails_naming_typed_errors() {
    let root = tree(
        &[(
            "crates/engine/src/bar.rs",
            "fn f(x: Option<u8>) -> Result<u8, String> { x.unwrap(); panic!() }\n",
        )],
        AT_TWO,
    );
    let findings = check(&root);
    assert!(
        findings.iter().any(|f| f
            .line
            .contains("bar.rs: 3 panic sites and string errors, ceiling 2")),
        "{:?}",
        findings.iter().map(|f| &f.line).collect::<Vec<_>>()
    );
    assert!(findings[0].remedy.contains("typed error"));
    assert_eq!(check_file(&root, "crates/engine/src/bar.rs").len(), 1);
}

#[test]
fn a_new_file_that_panics_fails() {
    let root = tree(
        &[
            ("crates/engine/src/bar.rs", TWICE),
            ("crates/engine/src/fresh.rs", ONCE),
        ],
        AT_TWO,
    );
    let findings = check(&root);
    assert_eq!(findings.len(), 1, "{:?}", findings.iter().map(|f| &f.line));
    assert!(findings[0].line.contains("absent from the baseline"));
    assert_eq!(check_file(&root, "crates/engine/src/fresh.rs").len(), 1);
}

#[test]
fn a_fall_asks_for_tighten_and_tighten_writes_it() {
    let root = tree(&[("crates/engine/src/bar.rs", ONCE)], AT_TWO);
    assert!(check(&root).iter().any(|f| f.line.contains("tighten")));
    tighten(&root).unwrap();
    assert!(check(&root).is_empty());
    let raises = fs::read_dir(root.join(POLICY.raises_dir()))
        .unwrap()
        .count();
    assert_eq!(raises, 1, "the cut is a fragment, never a baseline edit");
}

#[test]
fn an_expect_on_self_is_a_methods_own_call_and_not_counted() {
    let own = "fn parse(&mut self) { self.expect(&Tok::Comma); self\n.expect(&Tok::Dot); }\n";
    assert_eq!(sites_of(own), 0);
    let option = "fn f(&self, x: Option<u8>) { x.expect(\"a\"); self.field.expect(\"b\"); self.a.self.expect(\"c\"); }\n";
    assert_eq!(sites_of(option), 3);
}

#[test]
fn an_expect_on_self_counts_where_self_can_be_an_option() {
    let source = "impl<T> Invariant<T> for Option<T> { fn invariant(self) -> T { self.expect(\"held\") } }\n";
    assert_eq!(sites_of(source), 1);
    for target in [
        "&Option<T>",
        "&mut Result<T, E>",
        "std::option::Option<T>",
        "io::Result<T>",
    ] {
        let source = format!(
            "impl<T> Held<T> for {target} {{ fn held(self) -> T {{ self.expect(\"held\") }} }}\n"
        );
        assert_eq!(sites_of(&source), 1, "{target}");
    }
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
        let root = tree(
            &[
                ("crates/engine/src/lib.rs", declaration.as_str()),
                ("crates/engine/src/bar.rs", declaration.as_str()),
                ("crates/engine/src/test_support/pane.rs", ONCE),
                ("crates/engine/src/bar/test_support.rs", TWICE),
            ],
            "!budget 0\n",
        );
        let expected = if exempt { 0 } else { 3 };
        assert_eq!(measured(&root).unwrap(), expected, "{row}");
        let findings = check_file(&root, "crates/engine/src/bar/test_support.rs");
        assert_eq!(findings.is_empty(), exempt, "{row}");
    }
}
