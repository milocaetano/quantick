use super::*;

fn finding(at: (u32, u32), end: (u32, u32), severity: Severity, message: &str) -> Diagnostic {
    Diagnostic {
        line: at.0,
        column: at.1,
        end_line: end.0,
        end_column: end.1,
        severity,
        message: message.into(),
    }
}

/// The text each mark underlines.
fn underlined<'a>(problems: &Problems, text: &'a str) -> Vec<(&'a str, Severity)> {
    (problems.marks(text).iter())
        .map(|(bytes, severity)| (&text[bytes.clone()], *severity))
        .collect()
}

#[test]
fn underlines_cover_the_character_columns_past_non_ascii_text() {
    let text = "// média 📈\n/* ção */ plot(clse, \"é\");\n";
    let lint = quantick_script_lint::check(text);
    let problems = Problems::new(
        text,
        Found {
            lint,
            error_line: None,
        },
        None,
    );
    assert_eq!(underlined(&problems, text), [("clse", Severity::Warning)]);
    let found = vec![finding((1, 4), (1, 9), Severity::Warning, "média")];
    let problems = Problems::new(
        text,
        Found {
            lint: found,
            error_line: None,
        },
        None,
    );
    assert_eq!(underlined(&problems, text), [("média", Severity::Warning)]);
    // 'é' is two bytes and one character: the caret counts characters.
    assert_eq!(problems.caret(0, text), Some(3..8));
}

#[test]
fn an_empty_span_underlines_one_character() {
    let text = "plot(1\nab";
    let found = vec![
        finding((1, 6), (1, 6), Severity::Error, "here"),
        finding((1, 7), (1, 7), Severity::Error, "line end"),
        finding((2, 3), (2, 3), Severity::Error, "text end"),
    ];
    let problems = Problems::new(
        text,
        Found {
            lint: found,
            error_line: None,
        },
        None,
    );
    let error = Severity::Error;
    assert_eq!(
        underlined(&problems, text),
        [("1", error), ("1", error), ("b", error)]
    );
}

#[test]
fn a_byte_order_mark_is_not_a_column() {
    let text = "\u{feff}plot(x)";
    let found = vec![finding((1, 6), (1, 7), Severity::Error, "x")];
    let problems = Problems::new(
        text,
        Found {
            lint: found,
            error_line: None,
        },
        None,
    );
    assert_eq!(underlined(&problems, text), [("x", Severity::Error)]);
    assert_eq!(problems.caret(0, text), Some(6..7));
}

#[test]
fn a_row_selects_its_span_and_hover_names_its_finding() {
    let text = "const a = 1;\nplot(b);\n";
    let found = vec![finding(
        (2, 6),
        (2, 7),
        Severity::Error,
        "`b` is not defined",
    )];
    let problems = Problems::new(
        text,
        Found {
            lint: found,
            error_line: None,
        },
        None,
    );
    let [row] = problems.rows() else {
        panic!("{:?}", problems.rows())
    };
    assert!(row.error);
    assert_eq!(row.text, "2:6 `b` is not defined");
    assert_eq!(problems.caret(0, text), Some(18..19));
    assert_eq!(problems.hover(text, 18), Some("`b` is not defined"));
    assert_eq!(problems.hover(text, 19), None);
    assert_eq!(
        problems.caret(0, "plot"),
        Some(4..4),
        "kept inside a shorter text"
    );
}

#[test]
fn the_load_error_follows_the_lint_at_its_line() {
    let text = "indicator('x');\nconst a = 1;\nthrow a;\n";
    let found = Found {
        lint: vec![finding((2, 7), (2, 8), Severity::Warning, "unused")],
        error_line: Some(3),
    };
    let error = "JS_THROWN line 3: 1";
    let problems = Problems::new(text, found, Some(error));
    let texts: Vec<_> = problems.rows().iter().map(|row| &row.text[..]).collect();
    assert_eq!(texts, ["2:7 unused", error]);
    assert!(problems.rows()[1].error);
    assert_eq!(problems.caret(1, text), Some(29..29), "the start of line 3");
    assert_eq!(problems.summary().as_deref(), Some("1 error, 1 warning."));
    let lineless = Problems::new(text, Found::default(), Some("worker stopped"));
    assert_eq!(lineless.caret(0, text), None);
    assert_eq!(lineless.summary().as_deref(), Some("1 error."));
    assert_eq!(Problems::default().summary(), None);
}

#[test]
fn a_newer_text_has_no_underline_or_hover() {
    let text = "plot(b)";
    let found = vec![finding((1, 6), (1, 7), Severity::Error, "b")];
    let problems = Problems::new(
        text,
        Found {
            lint: found,
            error_line: None,
        },
        None,
    );
    assert_eq!(problems.marks(text).len(), 1);
    assert!(problems.marks("plot(bb)").is_empty());
    assert_eq!(problems.hover("plot(bb)", 5), None);
    assert_eq!(problems.rows().len(), 1, "the rows stay");
}

#[test]
fn a_load_error_the_lint_already_lists_is_listed_once() {
    let text = "plot(close";
    let lint = quantick_script_lint::check(text);
    assert!(
        lint.iter()
            .any(|finding| finding.severity == Severity::Error)
    );
    let found = Found {
        lint,
        error_line: Some(1),
    };
    let problems = Problems::new(text, found, Some("JS_SYNTAX line 1: expected )"));
    assert!(
        problems
            .rows()
            .iter()
            .all(|row| !row.text.starts_with("JS_SYNTAX"))
    );
    assert_eq!(problems.summary().as_deref(), Some("1 error."));
    let elsewhere = Found {
        lint: vec![finding((1, 1), (1, 2), Severity::Error, "too long")],
        error_line: Some(2),
    };
    let problems = Problems::new(text, elsewhere, Some("JS_SYNTAX line 2: x"));
    assert_eq!(
        problems.rows().len(),
        2,
        "another line keeps the engine's row"
    );
}

#[test]
fn hover_says_nothing_past_a_line_end() {
    let text = "plot(b)\n";
    let found = vec![finding((1, 6), (2, 1), Severity::Error, "b")];
    let problems = Problems::new(
        text,
        Found {
            lint: found,
            error_line: None,
        },
        None,
    );
    assert_eq!(problems.hover(text, 5), Some("b"));
    assert_eq!(problems.hover(text, 7), None, "the line end");
    assert_eq!(problems.hover(text, 8), None, "past the text");
}
