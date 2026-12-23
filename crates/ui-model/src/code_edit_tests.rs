//! Each row is text, a key and the text after it: `|` is the cursor and `^`
//! the other end of a selection.
use super::EditKey::{CloseBrace, Enter, Indent, Outdent, ToggleComment};
use super::*;

fn marked(row: &str) -> (String, Selection) {
    let mut text = String::new();
    let (mut cursor, mut anchor) = (None, None);
    for c in row.chars() {
        let here = text.chars().count();
        match c {
            '|' => cursor = Some(here),
            '^' => anchor = Some(here),
            c => text.push(c),
        }
    }
    let cursor = cursor.expect("a cursor");
    let anchor = anchor.unwrap_or(cursor);
    (text, Selection { anchor, cursor })
}

fn check(rows: &[(&str, EditKey, &str)]) {
    for (before, key, after) in rows {
        let (mut text, selection) = marked(before);
        let moved = press(&mut text, selection, *key).unwrap_or(selection);
        let (expected, at) = marked(after);
        assert_eq!((text, moved), (expected, at), "{key:?} on {before:?}");
    }
}

#[test]
fn enter_keeps_the_indent_and_opens_a_level_after_a_bracket() {
    check(&[
        ("|", Enter, "\n|"),
        ("a|", Enter, "a\n|"),
        ("    a|b", Enter, "    a\n    |b"),
        ("if (x) {|", Enter, "if (x) {\n    |"),
        ("    plot(|", Enter, "    plot(\n        |"),
        ("  const a = [ |", Enter, "  const a = [ \n      |"),
        ("\tif {|", Enter, "\tif {\n\t    |"),
        // The cursor inside the indent keeps only what is before it.
        ("  |  a", Enter, "  \n  |  a"),
        ("  a^b\nc|d", Enter, "  a\n  |d"),
        ("  // média {|\n", Enter, "  // média {\n      |\n"),
    ]);
}

#[test]
fn a_brace_at_the_start_of_a_line_closes_a_level() {
    check(&[
        ("a\n        |", CloseBrace, "a\n    }|"),
        ("      |", CloseBrace, "    }|"),
        ("\t|", CloseBrace, "}|"),
        ("|", CloseBrace, "}|"),
        ("    a|", CloseBrace, "    a}|"),
        ("    ^old| x", CloseBrace, "}| x"),
        ("    é|", CloseBrace, "    é}|"),
    ]);
}

#[test]
fn tab_and_shift_tab_move_the_line_or_the_selected_lines() {
    check(&[
        ("|a", Indent, "    |a"),
        ("ab|c", Indent, "ab  |c"),
        ("é|", Indent, "é   |"),
        ("|", Indent, "    |"),
        // Lines selected whole stay selected whole.
        ("^a\n  b\n\nc|", Indent, "^    a\n    b\n\n    c|"),
        // The cursor first, and a last line only reached at its start.
        ("x|x\ny\n^z", Indent, "    x|x\n    y\n^z"),
        ("    a|", Outdent, "a|"),
        ("      a|", Outdent, "    a|"),
        ("\ta|", Outdent, "a|"),
        ("a|", Outdent, "a|"),
        ("  |  a", Outdent, "|a"),
        ("  ^  a\n\n\tb\n  ç|", Outdent, "^a\n\nb\nç|"),
    ]);
}

#[test]
fn ctrl_slash_comments_lines_out_and_back_in() {
    check(&[
        ("a|", ToggleComment, "// a|"),
        ("|", ToggleComment, "// |"),
        ("// a|", ToggleComment, "a|"),
        ("  //a|", ToggleComment, "  a|"),
        ("/|/ a", ToggleComment, "|a"),
        ("^  a\n\n    é|", ToggleComment, "^  // a\n\n  //   é|"),
        ("^  // a\n\n  //   é|", ToggleComment, "^  a\n\n    é|"),
        // One line not commented yet: every line gets one more mark.
        ("^// a\nb|", ToggleComment, "^// // a\n// b|"),
        ("a\n^b\n|c", ToggleComment, "a\n^// b\n|c"),
    ]);
}

#[test]
fn a_key_that_changes_nothing_says_so() {
    let nowhere = Selection {
        anchor: 9,
        cursor: 9,
    };
    let mut text = "a\n".to_owned();
    assert_eq!(press(&mut text, nowhere, Outdent), None);
    let end = Selection {
        anchor: 3,
        cursor: 3,
    };
    let past_the_end = press(&mut text, nowhere, Enter);
    assert_eq!((text.as_str(), past_the_end), ("a\n\n", Some(end)));
}

#[test]
fn a_chord_is_an_editing_key_only_as_listed() {
    for (name, shift, ctrl, alt, key) in [
        ("Tab", false, false, false, Some(Indent)),
        ("Tab", true, false, false, Some(Outdent)),
        ("Enter", false, false, false, Some(Enter)),
        ("Enter", true, false, false, Some(Enter)),
        ("Enter", false, true, false, None),
        ("Slash", false, true, false, Some(ToggleComment)),
        ("Slash", false, false, false, None),
        ("A", false, true, false, None),
    ] {
        let read = EditKey::chord(name, shift, ctrl, alt);
        assert_eq!(read, key, "{name} shift {shift} ctrl {ctrl} alt {alt}");
    }
}

#[test]
fn each_key_that_changes_the_text_is_one_undo_step() {
    let start = Selection {
        anchor: 1,
        cursor: 1,
    };
    assert!(press_all("{", start, &[Outdent]).is_empty());
    let steps = press_all("{", start, &[Enter, Outdent, Outdent, CloseBrace]);
    let texts: Vec<_> = steps
        .iter()
        .map(|(at, text)| (at.cursor, text.as_str()))
        .collect();
    assert_eq!(texts, [(1, "{"), (6, "{\n    "), (2, "{\n"), (3, "{\n}")]);
}

#[test]
fn keys_and_typing_in_one_frame_keep_their_order() {
    let key = |event: &char| (*event == '>').then_some(Indent);
    for (frame, keys, field, later) in [
        ("ab", 0, "ab", ""),
        (">>ab", 2, "ab", ""),
        ("ab>c>", 0, "ab", ">c>"),
        (">a>b", 1, "a", ">b"),
        ("", 0, "", ""),
    ] {
        let mut events: Vec<char> = frame.chars().collect();
        let (taken, rest) = take_keys(&mut events, key);
        let text = |events: Vec<char>| events.into_iter().collect::<String>();
        let split = (taken.len(), text(events), text(rest));
        assert_eq!(split, (keys, field.into(), later.into()), "{frame}");
    }
}

#[test]
fn a_source_too_long_to_colour_while_typing_is_plain() {
    let longest = "x".repeat(MAX_COLOURED_BYTES);
    assert_eq!(colour_language("line.js", &longest), "js");
    assert_eq!(colour_language("line.js", &(longest + "x")), "");
    assert_eq!(colour_language("line", ""), "");
}
