use super::*;

const SOURCE: &str = "const a = 'é';\nplot(a); // fim";

#[test]
fn the_pieces_cover_the_text_in_each_theme() {
    let mut colours = SourceColours::default();
    for (dark, palette) in [(true, &DARK), (false, &LIGHT)] {
        assert!(colours.follow("a.js", SOURCE, dark));
        let shown: Vec<_> = (colours.pieces().iter())
            .map(|(range, colour)| (&SOURCE[range.clone()], *colour))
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
    assert!(colours.follow("a.js", SOURCE, true));
    for _ in 0..3 {
        assert!(!colours.follow("a.js", SOURCE, true));
    }
    assert_eq!(colours.reads(), 1);
    assert!(colours.follow("a.js", "x", true));
    assert_eq!(colours.reads(), 2);
}

#[test]
fn another_script_keeps_no_colour_of_the_last_one() {
    let mut colours = SourceColours::default();
    colours.follow("a.js", SOURCE, true);
    let broken = SOURCE.replace("const", "const (");
    colours.follow("b.js", &broken, true);
    assert_eq!(colours.pieces(), [(0..broken.len(), DARK.text)]);
    colours.follow("b.js", "", true);
    assert_eq!(colours.pieces(), [(0..0, DARK.text)]);
}
