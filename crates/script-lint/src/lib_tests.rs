use super::*;

/// `(line, column, severity, message)` of every finding.
fn found(source: &str) -> Vec<(u32, u32, Severity, String)> {
    check(source)
        .into_iter()
        .map(|d| (d.line, d.column, d.severity, d.message))
        .collect()
}

fn errors(source: &str) -> Vec<Diagnostic> {
    (check(source).into_iter())
        .filter(|d| d.severity == Severity::Error)
        .collect()
}

#[test]
fn a_sound_script_has_no_findings() {
    let source = "indicator(\"EMA\", { overlay: true });\n\
                  const length = input.int(\"Length\", 20);\n\
                  state.n = (state.n ?? 0) + 1;\n\
                  if (!barstate.isconfirmed || position.side === \"flat\") return;\n\
                  plot(Math.max(ta.ema(close, length), Number.NaN), \"EMA\");\n";
    assert_eq!(found(source), []);
}

#[test]
fn the_shipped_templates_have_no_findings() {
    use quantick_indicators::javascript::{ENTRY_RISK_LOCK, LOCK_TEMPLATE, TEMPLATES};
    for (role, source) in TEMPLATES
        .into_iter()
        .chain([("lock", LOCK_TEMPLATE), ("entry risk", ENTRY_RISK_LOCK)])
    {
        assert_eq!(found(source), [], "{role}");
    }
}

#[test]
fn a_syntax_error_on_line_three_reports_line_three() {
    let source = "indicator(\"x\");\nconst a = 1;\nconst b = ;\n";
    let errors = errors(source);
    let first = errors.first().expect("an error");
    assert_eq!((first.line, first.column), (3, 11));
    assert_eq!((first.end_line, first.end_column), (3, 12));
    assert!(!first.message.is_empty());
}

#[test]
fn every_syntax_error_the_parser_recovers_from_is_reported() {
    let source = "let a = 1;\nlet a = 2;\nwith (state) {}\n";
    let lines: Vec<u32> = errors(source).iter().map(|d| d.line).collect();
    assert_eq!(lines, [2, 3]);
}

#[test]
fn a_brace_that_closes_nothing_is_reported_where_it_stands() {
    let errors = errors("const a = 1;\n}\nconst b = 2;\n");
    assert_eq!(errors.first().map(|d| (d.line, d.column)), Some((2, 1)));
}

#[test]
fn columns_count_characters_past_non_ascii_text() {
    let source = "// média móvel 📈\n/* ção */ plot(clse, \"é\");\n";
    assert_eq!(
        found(source),
        [(2, 16, Severity::Warning, "unknown name `clse`".to_owned())]
    );
    let end = check(source).first().map(|d| (d.end_line, d.end_column));
    assert_eq!(end, Some((2, 20)));
}

#[test]
fn a_misspelt_member_of_the_script_model_is_an_unknown_name() {
    assert_eq!(
        found("plot(ta.emma(close, 9), \"x\");"),
        [(1, 9, Severity::Warning, "unknown name `ta.emma`".to_owned())]
    );
}

#[test]
fn a_name_the_script_declares_is_known_even_when_it_hides_a_global() {
    assert_eq!(found("const ta = { emma: 1 };\nplot(ta.emma, \"x\");"), []);
    assert_eq!(
        found("function f(v) { return v; }\nplot(f(close[0]), \"x\");"),
        []
    );
}

#[test]
fn what_the_sandbox_lacks_is_an_unknown_name() {
    let names: Vec<String> = (check("Date.now(); console.log(1);").into_iter())
        .map(|d| d.message)
        .collect();
    assert_eq!(names, ["unknown name `Date`", "unknown name `console`"]);
}

#[test]
fn every_name_the_type_file_declares_is_known() {
    let model = model();
    for name in [
        "indicator",
        "strategy",
        "close",
        "ta",
        "input",
        "plot",
        "alert",
    ] {
        assert!(model.names.contains(name), "{name}");
    }
    assert!(model.members["ta"].contains("crossunder"));
    assert!(model.members["input"].contains("source"));
}

/// The longest source `script.check` takes, filled with `piece`.
fn filled(piece: &str) -> String {
    piece.repeat(MAX_BYTES / piece.len())
}

/// The parser recurses once per level of nesting, and a half-typed script
/// nests as deep as it is long; a stack overflow would end the process.
#[test]
fn a_source_nested_as_deep_as_it_is_long_is_answered_not_overflowed() {
    for piece in [
        "(",
        "[",
        "{",
        "!",
        "a=>",
        "if(a)",
        "`${",
        "x?y:",
        "function f(){",
        "1+",
    ] {
        let found = check(&filled(piece));
        assert!(!found.is_empty(), "{piece}");
    }
    assert_eq!(check(&format!("let a = 1{};", "+1".repeat(32_000))), []);
}

#[test]
fn a_source_over_the_size_limit_is_refused_unread() {
    let errors = errors(&"(".repeat(MAX_BYTES + 1));
    assert_eq!(errors.len(), 1);
    assert_eq!((errors[0].line, errors[0].column), (1, 1));
}

#[test]
fn a_bad_regular_expression_is_a_syntax_error() {
    let errors = errors("const a = 1;\nconst r = /(/;\n");
    assert_eq!(errors.first().map(|d| d.line), Some(2));
}

#[test]
fn arguments_is_known_in_the_body_the_host_wraps() {
    assert_eq!(found("plot(arguments.length, \"a\");"), []);
}

#[test]
fn a_byte_order_mark_takes_no_column() {
    let first = errors("\u{feff}const b = ;").first().map(|d| d.column);
    assert_eq!(first, Some(11));
}

/// A position costs the length of its line, so a long line of findings must
/// not be placed one by one.
#[test]
fn only_the_first_findings_are_placed() {
    let found = check(&filled("a;"));
    assert_eq!(found.len(), MAX_FINDINGS);
    assert_eq!(found.last().map(|d| (d.line, d.column)), Some((1, 199)));
}

#[test]
fn what_would_make_a_promise_is_an_error_at_its_line() {
    for source in [
        "async function f() {}",
        "async function* g() {}",
        "const f = async () => 1;",
        "const o = { async m() {} };",
        "import('x');",
        "function f() { await 1; }\nasync () => { for await (const a of []) {} };",
    ] {
        let source = format!("const a = 1;\n{source}");
        assert!(!errors(&source).is_empty(), "{source}");
        assert_eq!(first_promise(&source).map(|d| d.line), Some(2), "{source}");
    }
    assert_eq!(errors("import('x');")[0].message, NO_PROMISES);
    let words = "// async await import\nconst note = 'import';\nconst asyncly = note;";
    assert_eq!(first_promise(words), None);
}

/// The engine's check reads the wrapped source, longer than a checked draft.
#[test]
fn the_longest_wrapped_source_is_read_and_a_longer_one_refused() {
    for piece in ["(", "[", "-", "{", "a=>", "x?y:"] {
        let mut source = "// await\n".to_owned();
        while source.len() + piece.len() <= MAX_WRAPPED_BYTES {
            source.push_str(piece);
        }
        assert!(first_promise(&source).is_some(), "{piece}");
    }
    let regex = format!("// await\n/{}", "(".repeat(MAX_WRAPPED_BYTES - 16));
    assert!(first_promise(&regex).is_some());
    let long = "// await\n".repeat(MAX_WRAPPED_BYTES);
    let message = first_promise(&long).map(|d| d.message).unwrap_or_default();
    assert!(message.starts_with("a script this long"), "{message}");
}
