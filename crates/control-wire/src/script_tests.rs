use super::*;

/// The span is the reported line's own bytes, multi-byte text included; a
/// fault that names no line, or one past the end, still answers.
#[test]
fn a_load_error_spans_the_line_the_engine_names() {
    let source = "indicator(\"ré\");\r\nx = ;\n// é";
    let rows = [
        (Some(1), (0, 17, 1)),
        (Some(2), (19, 24, 2)),
        (Some(3), (25, 30, 3)),
        (Some(9), (30, 30, 9)),
        (None, (0, 30, 1)),
    ];
    for (line, expected) in rows {
        let error = JsError {
            code: "JS_SYNTAX",
            line,
            message: "unexpected token".to_owned(),
        };
        let reported = load_error(&error, source);
        assert_eq!(reported.code.as_str(), codes::INVALID_REQUEST);
        let details = reported.context.details.expect("the diagnostics are data");
        let diagnostic: ScriptDiagnostic =
            serde_json::from_value(details["diagnostics"][0].clone()).unwrap();
        assert_eq!(
            (diagnostic.start, diagnostic.end, diagnostic.line),
            expected,
            "{line:?}"
        );
        assert_eq!(
            (diagnostic.column, diagnostic.code.as_str()),
            (1, "JS_SYNTAX")
        );
        assert!(diagnostic.notes[0].starts_with("Fix: "));
    }
}
