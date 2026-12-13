use super::*;

#[test]
fn line_col_is_one_based_and_counts_chars() {
    let source = "abc\ndef ghi\n";
    assert_eq!(Span::new(0, 1).line_col(source), (1, 1));
    assert_eq!(Span::new(4, 5).line_col(source), (2, 1));
    assert_eq!(Span::new(8, 9).line_col(source), (2, 5));
}

#[test]
fn line_col_survives_a_span_inside_a_character() {
    // A file ending in a multi-byte character without a trailing newline
    // produces an end-of-line span at `len - 1`: the middle of that
    // character. Rendering it must report a position, not panic.
    let source = "x = // ré";
    let inside = source.len() - 1;
    assert!(!source.is_char_boundary(inside), "the case under test");
    assert_eq!(Span::at(inside).line_col(source), (1, 9));
}

#[test]
fn render_matches_the_documented_shape() {
    let source = "//@version=5\nrequest.security(x)\n";
    let start = source.find("request").unwrap();
    let err = PineError::new(
        ErrorCode::PineNoSecurity,
        Span::new(start, start + 7),
        "request.security is not supported on activity-sampled charts",
    )
    .with_note("tick/volume/dollar bars have no timeframes to request");
    let rendered = err.render("file.pine", source);
    assert!(
        rendered.starts_with("file.pine:2:1: request.security is not supported"),
        "{rendered}"
    );
    assert!(rendered.contains("(PINE_NO_SECURITY)"), "{rendered}");
    assert!(rendered.contains("note: tick/volume"), "{rendered}");
}
