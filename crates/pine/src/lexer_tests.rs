use super::*;

fn kinds(source: &str) -> Vec<Tok> {
    lex(source)
        .expect("fixture lexes")
        .tokens
        .into_iter()
        .map(|t| t.tok)
        .collect()
}

/// Found by the source property: an unknown escape stepped two bytes,
/// landing inside a multi-byte character, and the next read panicked.
#[test]
fn an_unknown_escape_of_a_multi_byte_character_is_an_error_not_a_panic() {
    for source in ["'\\é'", "\"\\€\"", "'\\"] {
        let errors = lex(source).expect_err(source);
        assert!(
            errors
                .iter()
                .all(|error| error.code == ErrorCode::PineLex && error.span.end <= source.len()),
            "{source}: {errors:?}"
        );
    }
    let errors = lex("'\\é'").expect_err("unknown escape");
    assert_eq!(errors.len(), 1, "the string still closes: {errors:?}");
    assert_eq!(errors[0].message, "unknown escape sequence");
}

#[test]
fn a_flat_script_is_lines_of_tokens() {
    let toks = kinds("a = 1\nb = a + 2.5\n");
    assert_eq!(
        toks,
        vec![
            Tok::Ident("a".into()),
            Tok::Eq,
            Tok::Int(1),
            Tok::Newline,
            Tok::Ident("b".into()),
            Tok::Eq,
            Tok::Ident("a".into()),
            Tok::Plus,
            Tok::Float(2.5),
            Tok::Newline,
            Tok::Eof,
        ]
    );
}

#[test]
fn blocks_emit_indent_and_dedent() {
    let toks = kinds("if x\n    y = 1\nz = 2\n");
    assert_eq!(
        toks,
        vec![
            Tok::KwIf,
            Tok::Ident("x".into()),
            Tok::Newline,
            Tok::Indent,
            Tok::Ident("y".into()),
            Tok::Eq,
            Tok::Int(1),
            Tok::Newline,
            Tok::Dedent,
            Tok::Ident("z".into()),
            Tok::Eq,
            Tok::Int(2),
            Tok::Newline,
            Tok::Eof,
        ]
    );
}

#[test]
fn eof_closes_every_open_block() {
    let toks = kinds("if x\n    if y\n        z = 1");
    let dedents = toks.iter().filter(|t| **t == Tok::Dedent).count();
    assert_eq!(dedents, 2);
    assert_eq!(toks.last(), Some(&Tok::Eof));
}

#[test]
fn unclosed_brackets_continue_the_line() {
    let toks = kinds("f(a,\n   b)\n");
    assert!(
        !toks[..toks.len() - 2].contains(&Tok::Newline),
        "no newline inside the call: {toks:?}"
    );
    assert!(!toks.contains(&Tok::Indent), "no block: {toks:?}");
}

#[test]
fn trailing_operator_continues_the_line() {
    let toks = kinds("a = 1 +\n     2\n");
    assert_eq!(
        toks,
        vec![
            Tok::Ident("a".into()),
            Tok::Eq,
            Tok::Int(1),
            Tok::Plus,
            Tok::Int(2),
            Tok::Newline,
            Tok::Eof,
        ]
    );
}

#[test]
fn blank_and_comment_lines_do_not_disturb_blocks() {
    let toks = kinds("if x\n    a = 1\n\n    // note\n    b = 2\n");
    let indents = toks.iter().filter(|t| **t == Tok::Indent).count();
    let dedents = toks.iter().filter(|t| **t == Tok::Dedent).count();
    assert_eq!(indents, 1, "{toks:?}");
    assert_eq!(dedents, 1, "{toks:?}");
}

#[test]
fn a_bad_dedent_is_a_pine_indent_error() {
    let errors = lex("if x\n        a = 1\n    b = 2\n").unwrap_err();
    assert_eq!(errors.len(), 1);
    assert_eq!(errors[0].code, ErrorCode::PineIndent);
    let (line, _) = errors[0].span.line_col("if x\n        a = 1\n    b = 2\n");
    assert_eq!(line, 3);
}

#[test]
fn version_directive_is_read_from_a_comment() {
    let out = lex("//@version=5\nplot(close)\n").expect("lexes");
    assert_eq!(out.version.map(|(v, _)| v), Some(5));
}

#[test]
fn literals_cover_the_dialect() {
    let toks = kinds("x = \"hi\\n\" + 'y'\nc = #FF00AA\nd = #FF00AA80\ne = 1.5e3\n");
    assert!(toks.contains(&Tok::Str("hi\n".into())));
    assert!(toks.contains(&Tok::Str("y".into())));
    assert!(toks.contains(&Tok::ColorLit(0xFF00_AAFF)));
    assert!(toks.contains(&Tok::ColorLit(0xFF00_AA80)));
    assert!(toks.contains(&Tok::Float(1500.0)));
}

#[test]
fn history_operator_tokens_after_ident() {
    let toks = kinds("y = close[1]\n");
    assert_eq!(
        toks,
        vec![
            Tok::Ident("y".into()),
            Tok::Eq,
            Tok::Ident("close".into()),
            Tok::LBracket,
            Tok::Int(1),
            Tok::RBracket,
            Tok::Newline,
            Tok::Eof,
        ]
    );
}

#[test]
fn multiple_errors_are_all_reported() {
    let errors = lex("a = \"unterminated\nb = #ZZZ\n").unwrap_err();
    assert!(errors.len() >= 2, "{errors:?}");
}

#[test]
fn spans_point_at_the_token() {
    let source = "abc = 42\n";
    let out = lex(source).expect("lexes");
    let ident = &out.tokens[0];
    assert_eq!(&source[ident.span.start..ident.span.end], "abc");
    let int = &out.tokens[2];
    assert_eq!(&source[int.span.start..int.span.end], "42");
}
