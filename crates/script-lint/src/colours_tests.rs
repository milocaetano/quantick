use super::Class::{Comment, Identifier, Keyword, Number, Punctuation, Regex, String as Text};
use super::*;

/// Each part of `source` as its text and class, as [`Colours::follow`]
/// answers it after the texts of `before`.
fn parts<'a>(before: &[&str], source: &'a str) -> Vec<(&'a str, Class)> {
    let mut colours = Colours::default();
    for text in before {
        colours.follow(text);
    }
    let spans = colours.follow(source).iter();
    let parts: Vec<_> = spans
        .map(|span| (&source[span.range.clone()], span.class))
        .collect();
    parts
}

/// The parts with something to colour, without the names and the punctuation.
fn coloured<'a>(before: &[&str], source: &'a str) -> Vec<(&'a str, Class)> {
    let mut parts = parts(before, source);
    parts.retain(|(_, class)| !matches!(class, Identifier | Punctuation));
    parts
}

const SCRIPT: &str = "// média móvel\n\
    const length = input.int(\"período\", 20);\n\
    function f(v) {\n    /* one\n    two */\n    return v / 2;\n}\n\
    const r = /[a-z]+/g;\n\
    plot(f(close), `é ${length} fim`);\n";

#[test]
fn each_part_has_the_class_the_parser_reads_it_as() {
    assert_eq!(
        coloured(&[], SCRIPT),
        [
            ("// média móvel", Comment),
            ("const", Keyword),
            ("\"período\"", Text),
            ("20", Number),
            ("function", Keyword),
            ("/* one\n    two */", Comment),
            ("return", Keyword),
            ("2", Number),
            ("const", Keyword),
            ("/[a-z]+/g", Regex),
            ("`é ${", Text),
            ("} fim`", Text),
        ]
    );
    let names = parts(&[], "a.default = { on: null };\nfor (const b of c) {}\n");
    for (part, class) in [("default", Identifier), ("null", Keyword)] {
        assert!(names.contains(&(part, class)), "{part}: {names:?}");
    }
    assert_eq!(
        names
            .iter()
            .filter(|part| **part == ("of", Keyword))
            .count(),
        1
    );
}

/// What the host allows in a script's body is read as `check` reads it.
#[test]
fn the_shipped_templates_are_read_whole() {
    for (role, source) in quantick_indicators::javascript::TEMPLATES {
        assert_eq!(read(source).1, source.len(), "{role}");
    }
    assert_eq!(
        coloured(&[], "if (a) return;"),
        [("if", Keyword), ("return", Keyword)]
    );
}

/// Half-typed code keeps the colours of all that the edit did not touch.
#[test]
fn an_unmatched_bracket_or_quote_keeps_the_colours_elsewhere() {
    let whole = parts(&[], SCRIPT);
    for typed in ["{", "(", "\"", "'", "`", "/*", "= ", "const x = ", ")", "}"] {
        for at in [0, SCRIPT.find("function").unwrap(), SCRIPT.len()] {
            let broken = format!("{}{typed}{}", &SCRIPT[..at], &SCRIPT[at..]);
            let left = parts(&[SCRIPT], &broken);
            for (part, class) in &whole {
                let kept = |(text, of): &(&str, Class)| of == class && text.contains(part);
                assert!(left.iter().any(kept), "{typed} at {at}: {part} in {left:?}");
            }
            assert_eq!(parts(&[SCRIPT, &broken], SCRIPT), whole, "undone");
        }
    }
}

/// What is typed in a comment or a string of a broken script is part of it.
#[test]
fn typing_in_a_part_of_a_broken_script_grows_that_part() {
    let whole = "// a note\nplot(\"name\", 1);\nif (x) {}";
    let broken = &whole.replace('1', "(");
    let note = &broken.replace("note", "note, é");
    let both = note.replace("name", "na me");
    let grown = coloured(&[whole, broken, note], &both);
    let expected = [
        ("// a note, é", Comment),
        ("\"na me\"", Text),
        ("if", Keyword),
    ];
    assert_eq!(grown, expected);
    let below = broken.replace("note", "note\nx");
    let split = coloured(&[whole, broken], &below);
    assert_eq!(
        split[0],
        ("// a note", Comment),
        "a new line leaves the comment"
    );
}

#[test]
fn a_block_comment_and_a_template_open_and_close() {
    let source = "const a = 1;\nconst b = 2;\nconst c = 3;\n";
    let opened = source.replace("const b", "/* const b");
    let closed = opened.replace("2;", "2; */");
    assert_eq!(
        coloured(&[source], &opened).len(),
        6,
        "kept while it is open"
    );
    let one = [("/* const b = 2; */", Comment)];
    assert_eq!(coloured(&[source, &opened], &closed)[2..3], one);
    assert_eq!(
        coloured(&[source, &opened, &closed], source),
        coloured(&[], source)
    );

    let opened = source.replace("2;", "`2;");
    let closed = source.replace("2;", "`2;\nx`;");
    let one = [("`2;\nx`", Text)];
    assert_eq!(coloured(&[source, &opened], &closed)[3..4], one);
}

/// The first text is broken already: what stands before the top-level line
/// that fails is read, and the rest is plain.
#[test]
fn a_script_opened_broken_shows_what_can_be_read() {
    let sound = "const a = 1;\nfunction f() {\n    return a;\n}\n";
    let read = coloured(&[], sound);
    for broken in ["const b = ;\n", "if (a) {\n    plot(;\n}\n", "plot(\"a\n"] {
        let source = format!("{sound}{broken}const c = 3;\n");
        let shown = coloured(&[], &source);
        assert!(shown.starts_with(&read), "{broken}: {shown:?}");
        assert!(!shown.contains(&("3", Number)), "{broken}");
    }
    assert_eq!(coloured(&[], "function f() {\n    const a = 1;\n"), []);
}

#[test]
fn windows_line_ends_are_no_part() {
    let source = SCRIPT.replace('\n', "\r\n");
    let texts = coloured(&[], &source);
    assert_eq!(texts[0], ("// média móvel", Comment));
    assert_eq!(texts.len(), coloured(&[], SCRIPT).len());
}

#[test]
fn a_text_is_read_once_until_it_changes() {
    let mut colours = Colours::default();
    for _ in 0..3 {
        colours.follow(SCRIPT);
    }
    assert_eq!(colours.reads(), 1);
    colours.follow("");
    assert!(colours.follow("a").len() == 1 && colours.reads() == 3);
}

#[test]
fn a_source_over_the_size_limit_is_plain() {
    let longest = "a;".repeat(MAX_BYTES / 2);
    let mut colours = Colours::default();
    assert_eq!(colours.follow(&longest).len(), MAX_BYTES);
    assert_eq!(colours.follow(&(longest + " ")), []);
}

/// A fixed sequence of edits: every answer is in order, in range and on
/// character boundaries, and a sound text reads as it does from fresh.
#[test]
fn random_edits_never_misplace_a_part() {
    let pieces = [
        "{",
        "}",
        "(",
        ")",
        "\"",
        "'",
        "`",
        "${",
        "/*",
        "*/",
        "//",
        "\n",
        "\r\n",
        "é",
        "📈",
        " ",
        "const a = 1;\n",
        "/",
        "x",
        "0",
        "\u{feff}",
        "\\",
    ];
    let mut state = 0x9E37_79B9_7F4A_7C15_u64;
    let mut random = |below: usize| {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        usize::try_from(state % below as u64).unwrap()
    };
    let mut source = SCRIPT.to_owned();
    let mut colours = Colours::default();
    for step in 0..2_000 {
        let from = source.floor_char_boundary(random(source.len() + 1));
        let to = source.ceil_char_boundary((from + random(6)).min(source.len()));
        source.replace_range(from..to, pieces[random(pieces.len())]);
        if step % 100 == 99 {
            source = SCRIPT.to_owned();
        }
        let spans = colours.follow(&source).to_vec();
        let mut end = 0;
        for span in &spans {
            assert!(
                span.range.start >= end,
                "step {step}: {span:?} in {source:?}"
            );
            assert!(!span.range.is_empty(), "step {step}: {span:?}");
            assert!(
                source.get(span.range.clone()).is_some(),
                "step {step}: {span:?}"
            );
            end = span.range.end;
        }
        let (fresh, read_to) = read(&source);
        if read_to == source.len() {
            assert_eq!(spans, fresh, "step {step}");
        }
    }
}

/// A half-typed script nests as deep as it is long.
#[test]
fn a_source_nested_as_deep_as_it_is_long_is_read_or_plain() {
    for piece in ["(", "[", "{", "!", "a=>", "`${", "1+", "function f(){"] {
        Colours::default().follow(&piece.repeat(MAX_BYTES / piece.len()));
    }
}
