//! Properties of the Pine front end over untrusted source: no text makes the
//! lexer, the parser or the compile behind them panic or overflow the stack,
//! every token and error points inside the source, and nesting past the
//! parser's bound is refused with an error instead of recursion. Inputs are
//! random text, fragment soup, and edits of the real scripts in the corpus.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::unreachable
)]

use std::fs;
use std::path::Path;

use proptest::prelude::*;
use proptest::sample::Index;
use quantick_pine::lexer::{Tok, lex};
use quantick_pine::parser::parse;
use quantick_pine::{compile, render_errors, validate};

/// Fragments of real Pine and of near misses, so generated text reaches the
/// parser and the passes instead of stopping at the first lexer error.
const FRAGMENTS: &[&str] = &[
    "//@version=5\n",
    "//@version=6\n",
    "indicator(\"t\")\n",
    "plot(",
    "close",
    "open",
    "x",
    "y",
    " = ",
    " := ",
    " += ",
    " + ",
    " - ",
    " * ",
    " / ",
    " % ",
    " == ",
    " > ",
    "(",
    ")",
    "[",
    "]",
    ", ",
    " ? ",
    " : ",
    " => ",
    "if ",
    "else",
    "for ",
    " to ",
    " by ",
    "while ",
    "switch ",
    "var ",
    "varip ",
    " and ",
    " or ",
    "not ",
    "true",
    "false",
    "na",
    "0",
    "1",
    "1.5",
    "1e309",
    "9223372036854775808",
    "#ff0000",
    "#zz",
    "\"s\"",
    "'s",
    "\n",
    "\n    ",
    "\n        ",
    "\n\t",
    "\n  ",
    " ",
    "ta.sma(",
    "math.max(",
    "array.new_float(",
    "array.get(",
    "input.int(",
    "alertcondition(",
    "strategy.entry(",
    "request.security(",
    "f(a) =>",
    "method ",
    "type ",
    "import ",
    "export ",
    "// c",
    "\\",
    "@",
    "é",
    "€",
];

fn pine_like_source() -> impl Strategy<Value = String> {
    prop::collection::vec(prop::sample::select(FRAGMENTS), 0..64).prop_map(|parts| parts.concat())
}

/// The scripts in `tests/corpus/ok`: valid Pine for the edits to break.
fn corpus_scripts() -> Vec<String> {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/corpus/ok");
    let mut paths: Vec<_> = fs::read_dir(&dir)
        .expect("ok corpus exists")
        .map(|entry| entry.expect("corpus entry").path())
        .collect();
    paths.sort();
    let scripts: Vec<String> = paths
        .iter()
        .map(|path| fs::read_to_string(path).expect("corpus script"))
        .collect();
    assert!(!scripts.is_empty(), "the ok corpus is empty");
    scripts
}

/// One edit a hand, a paste or a truncated download makes to a script.
#[derive(Clone, Debug)]
enum Edit {
    Delete(Index, usize),
    Insert(Index, &'static str),
    Duplicate(Index, usize),
    ReplaceByte(Index, u8),
    Truncate(Index),
}

fn edit() -> impl Strategy<Value = Edit> {
    prop_oneof![
        (any::<Index>(), 1_usize..32).prop_map(|(at, len)| Edit::Delete(at, len)),
        (any::<Index>(), prop::sample::select(FRAGMENTS))
            .prop_map(|(at, text)| Edit::Insert(at, text)),
        (any::<Index>(), 1_usize..64).prop_map(|(at, len)| Edit::Duplicate(at, len)),
        (any::<Index>(), any::<u8>()).prop_map(|(at, byte)| Edit::ReplaceByte(at, byte)),
        any::<Index>().prop_map(Edit::Truncate),
    ]
}

/// `script` after `edits`, as bytes so an edit may split a character; the
/// lossy decode is what reading such a file as text yields.
fn mutated(script: &str, edits: &[Edit]) -> String {
    let mut bytes = script.as_bytes().to_vec();
    for edit in edits {
        let at = |index: &Index| index.index(bytes.len() + 1);
        match edit {
            Edit::Delete(index, len) => {
                let start = at(index);
                bytes.drain(start..(start + len).min(bytes.len()));
            }
            Edit::Insert(index, text) => {
                let start = at(index);
                bytes.splice(start..start, text.bytes());
            }
            Edit::Duplicate(index, len) => {
                let start = at(index);
                let copy = bytes[start..(start + len).min(bytes.len())].to_vec();
                bytes.splice(start..start, copy);
            }
            Edit::ReplaceByte(index, byte) => {
                if !bytes.is_empty() {
                    let position = index.index(bytes.len());
                    bytes[position] = *byte;
                }
            }
            Edit::Truncate(index) => bytes.truncate(at(index)),
        }
    }
    String::from_utf8_lossy(&bytes).into_owned()
}

/// Every error is coded and its span lies inside the source it describes.
fn assert_structured(errors: &[quantick_pine::error::PineError], source: &str) {
    assert!(!errors.is_empty());
    for error in errors {
        assert!(error.span.start <= error.span.end, "{error:?}");
        assert!(error.span.end <= source.len(), "{error:?}");
    }
    let _ = render_errors(errors, "p.pine", source);
}

/// Lex, parse and compile `source`, checking what each stage promises.
fn exercise(source: &str) {
    match lex(source) {
        Ok(lexed) => {
            let last = lexed.tokens.last().expect("a lexed stream ends in Eof");
            assert_eq!(last.tok, Tok::Eof);
            for token in &lexed.tokens {
                assert!(token.span.start <= token.span.end, "{token:?}");
                assert!(token.span.end <= source.len(), "{token:?}");
            }
            if let Err(errors) = parse(&lexed.tokens) {
                assert_structured(&errors, source);
            }
        }
        Err(errors) => assert_structured(&errors, source),
    }
    if let Err(errors) = compile(source, "t") {
        assert_structured(&errors, source);
    }
    let _ = validate(source, "t");
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(512))]

    #[test]
    fn arbitrary_text_never_panics_the_front_end(source in "\\PC{0,256}") {
        exercise(&source);
    }

    #[test]
    fn arbitrary_bytes_never_panic_the_front_end(bytes in prop::collection::vec(any::<u8>(), 0..256)) {
        exercise(&String::from_utf8_lossy(&bytes));
    }

    #[test]
    fn pine_like_text_never_panics_the_front_end(source in pine_like_source()) {
        exercise(&source);
    }
}

proptest! {
    // Each case compiles a whole corpus script, so fewer cases buy the
    // same coverage time as the short inputs above.
    #![proptest_config(ProptestConfig::with_cases(128))]

    #[test]
    fn edited_corpus_scripts_never_panic_the_front_end(
        script in prop::sample::select(corpus_scripts()),
        edits in prop::collection::vec(edit(), 1..6),
    ) {
        exercise(&mutated(&script, &edits));
    }
}

/// One way a script can nest: `depth` levels of it around a literal.
fn nested(kind: &str, depth: usize) -> String {
    let body = match kind {
        "parens" => format!("{}1{}", "(".repeat(depth), ")".repeat(depth)),
        "calls" => format!("{}1{}", "math.abs(".repeat(depth), ")".repeat(depth)),
        "negation" => format!("{}1", "- ".repeat(depth)),
        "not" => format!("{}true ? 1 : 0", "not ".repeat(depth)),
        "ternary" => format!("{}0", "true ? 1 : ".repeat(depth)),
        "ternary_middle" => format!("{}0{}", "true ? ".repeat(depth), " : 1".repeat(depth)),
        "history" => format!("close{}", "[1]".repeat(depth)),
        "members" => format!("close{}", ".a".repeat(depth)),
        "binary" => format!("1{}", " + 1".repeat(depth)),
        "else_if" => {
            let mut source =
                String::from("//@version=5\nindicator(\"t\")\nx = 0\nif false\n x := 1\n");
            for _ in 0..depth {
                source.push_str("else if false\n x := 1\n");
            }
            source.push_str("plot(x)\n");
            return source;
        }
        "blocks" => {
            let mut source = String::from("//@version=5\nindicator(\"t\")\nx = 0\n");
            for level in 0..depth {
                source.push_str(&" ".repeat(level));
                source.push_str("if true\n");
            }
            source.push_str(&" ".repeat(depth));
            source.push_str("x := 1\nplot(x)\n");
            return source;
        }
        other => panic!("unknown nesting {other}"),
    };
    format!("//@version=5\nindicator(\"t\")\nx = {body}\nplot(x)\n")
}

const NESTINGS: [&str; 11] = [
    "parens",
    "calls",
    "negation",
    "not",
    "ternary",
    "ternary_middle",
    "history",
    "members",
    "binary",
    "blocks",
    "else_if",
];

/// Far past any script a person writes, and deep enough that unbounded
/// recursion would overflow a test thread's stack.
const HOSTILE_DEPTH: usize = 20_000;

/// Hostile depths end in an error naming the nesting, never in recursion
/// deep enough to abort the process.
#[test]
fn nesting_far_past_the_bound_is_an_error_not_a_stack_overflow() {
    for kind in NESTINGS {
        // Blocks cost the square of their depth in indentation.
        let depth = if kind == "blocks" {
            2_000
        } else {
            HOSTILE_DEPTH
        };
        let source = nested(kind, depth);
        let lexed = lex(&source);
        if let Ok(lexed) = &lexed {
            let _ = parse(&lexed.tokens);
        }
        let Err(errors) = compile(&source, "t") else {
            panic!("{kind}: {depth} levels compiled");
        };
        assert!(
            errors
                .iter()
                .any(|error| error.message.contains("nests deeper")),
            "{kind}: {}",
            render_errors(&errors, "p.pine", &source)
        );
    }
}

/// Ordinary depths still compile: the bound refuses only hostile input.
#[test]
fn nesting_a_person_writes_still_compiles() {
    // A member chain on a series is a type error at any depth.
    for kind in NESTINGS.into_iter().filter(|kind| *kind != "members") {
        let source = nested(kind, 16);
        if let Err(errors) = compile(&source, "t") {
            panic!("{kind}: {}", render_errors(&errors, "p.pine", &source));
        }
    }
}
