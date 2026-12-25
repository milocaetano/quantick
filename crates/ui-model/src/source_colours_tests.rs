use super::*;

const SOURCE: &str = "const a = 'é';\nplot(a); // fim";

#[test]
fn the_pieces_cover_the_text_in_each_theme() {
    let mut colours = SourceColours::default();
    for (dark, palette) in [(true, &DARK), (false, &LIGHT)] {
        assert!(colours.follow("a.js", SOURCE, dark, &[]));
        let shown: Vec<_> = (colours.pieces().iter())
            .map(|(range, colour, _)| (&SOURCE[range.clone()], *colour))
            .collect();
        let expected = [
            ("const", palette.keyword),
            (" a = ", palette.text),
            ("'é'", palette.string),
            (";\nplot(a); ", palette.text),
            ("// fim", palette.comment),
        ];
        assert_eq!(shown, expected);
    }
    assert_eq!(colours.reads(), 1, "another theme reads nothing again");
}

#[test]
fn nothing_is_read_until_the_text_changes() {
    let mut colours = SourceColours::default();
    assert!(colours.follow("a.js", SOURCE, true, &[]));
    for _ in 0..3 {
        assert!(!colours.follow("a.js", SOURCE, true, &[]));
    }
    assert_eq!(colours.reads(), 1);
    assert!(colours.follow("a.js", "x", true, &[]));
    assert_eq!(colours.reads(), 2);
}

#[test]
fn another_script_keeps_no_colour_of_the_last_one() {
    let mut colours = SourceColours::default();
    colours.follow("a.js", SOURCE, true, &[]);
    let broken = SOURCE.replace("const", "const (");
    colours.follow("b.js", &broken, true, &[]);
    assert_eq!(colours.pieces(), [(0..broken.len(), DARK.text, None)]);
    colours.follow("b.js", "", true, &[]);
    assert_eq!(colours.pieces(), [(0..0, DARK.text, None)]);
}

#[test]
fn marks_split_the_pieces_and_underline_their_characters() {
    use crate::script_problems::{Found, Problems};
    use quantick_script_lint::check;
    let source = "const a = 'é'; plot(nope);";
    let found = Found {
        lint: check(source),
        error_line: None,
    };
    let problems = Problems::new(source, found, None);
    let mut colours = SourceColours::default();
    assert!(colours.follow("a.js", source, true, problems.marks(source)));
    let underlined: Vec<_> = (colours.pieces().iter())
        .filter_map(|(range, _, line)| line.map(|line| (&source[range.clone()], line)))
        .collect();
    assert_eq!(underlined, [("nope", DARK.warning)]);
    let covered: usize = colours.pieces().iter().map(|(range, ..)| range.len()).sum();
    assert_eq!(covered, source.len(), "the pieces still cover the text");
    assert!(
        colours.follow("a.js", source, true, &[]),
        "marks gone, pieces change"
    );
    assert!(colours.pieces().iter().all(|(.., line)| line.is_none()));
}
