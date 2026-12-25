//! The colours of the source open in the script panel.
//!
//! Contract: the shell calls [`SourceColours::follow`] with the text it is
//! about to lay out and its problems' marks, and paints
//! [`SourceColours::pieces`], which cover all of that text. Nothing is read
//! again until the text, the marks or the theme changes.

use std::ops::Range;

use quantick_script_lint::{Class, Colours, Severity};

use crate::script_problems::Mark;

/// An sRGB colour, opaque.
pub type Rgb = [u8; 3];

/// The foreground each class of source has in one theme.
struct Palette {
    keyword: Rgb,
    string: Rgb,
    number: Rgb,
    comment: Rgb,
    /// Names, punctuation and what was not read.
    text: Rgb,
    regex: Rgb,
    /// The underline of an error, and of a warning.
    error: Rgb,
    warning: Rgb,
}

/// `base16-ocean.dark`, by Chris Kempson, as the default themes of
/// <https://github.com/trishume/syntect> carry it: the scopes `keyword`,
/// `string`, `constant.numeric`, `comment`, the foreground, `string.regexp`,
/// and its red and yellow.
const DARK: Palette = Palette {
    keyword: [0xB4, 0x8E, 0xAD],
    string: [0xA3, 0xBE, 0x8C],
    number: [0xD0, 0x87, 0x70],
    comment: [0x65, 0x73, 0x7E],
    text: [0xC0, 0xC5, 0xCE],
    regex: [0x96, 0xB5, 0xB4],
    error: [0xBF, 0x61, 0x6A],
    warning: [0xEB, 0xCB, 0x8B],
};

/// `Solarized (light)`, by Ethan Schoonover, from the same default themes and
/// the same scopes, and its red and yellow.
const LIGHT: Palette = Palette {
    keyword: [0x85, 0x99, 0x00],
    string: [0x2A, 0xA1, 0x98],
    number: [0x6C, 0x71, 0xC4],
    comment: [0x93, 0xA1, 0xA1],
    text: [0x65, 0x7B, 0x83],
    regex: [0x2A, 0xA1, 0x98],
    error: [0xDC, 0x32, 0x2F],
    warning: [0xB5, 0x89, 0x00],
};

impl Palette {
    fn of(&self, class: Class) -> Rgb {
        match class {
            Class::Keyword => self.keyword,
            Class::String => self.string,
            Class::Number => self.number,
            Class::Comment => self.comment,
            Class::Identifier | Class::Punctuation => self.text,
            Class::Regex => self.regex,
        }
    }

    fn underline(&self, severity: Severity) -> Rgb {
        match severity {
            Severity::Error => self.error,
            Severity::Warning => self.warning,
        }
    }
}

/// Bytes of the text, their colour and their underline's.
pub type Piece = (Range<usize>, Rgb, Option<Rgb>);

/// The colours of one text field's source, across frames.
#[derive(Debug, Default)]
pub struct SourceColours {
    /// The script, text, theme and marks the pieces are of.
    seen: Option<(String, String, bool, Vec<Mark>)>,
    parts: Colours,
    pieces: Vec<Piece>,
}

impl SourceColours {
    /// Colour `source`, the text of script `id`, for a dark or a light theme,
    /// underlining its `marks`; whether the pieces changed.
    pub fn follow(&mut self, id: &str, source: &str, dark: bool, marks: &[Mark]) -> bool {
        let same = |(script, text, theme, seen): &(String, String, bool, Vec<Mark>)| {
            *theme == dark && script == id && text == source && seen == marks
        };
        if self.seen.as_ref().is_some_and(same) {
            return false;
        }
        if self.seen.as_ref().is_some_and(|(script, ..)| script != id) {
            self.parts = Colours::default();
        }
        let palette = if dark { &DARK } else { &LIGHT };
        let mut coloured = Vec::new();
        for span in self.parts.follow(source) {
            let colour = palette.of(span.class);
            if colour != palette.text {
                push(&mut coloured, span.range.start, palette.text);
                push(&mut coloured, span.range.end, colour);
            }
        }
        push(&mut coloured, source.len(), palette.text);
        self.pieces = underline(coloured, marks, palette);
        if self.pieces.is_empty() {
            // An empty field still takes a line's height from its one piece.
            self.pieces.push((0..0, palette.text, None));
        }
        self.seen = Some((id.to_owned(), source.to_owned(), dark, marks.to_vec()));
        true
    }

    /// The bytes of each piece, its colour and its underline's: in order,
    /// from the first byte of the text to its last.
    #[must_use]
    pub fn pieces(&self) -> &[Piece] {
        &self.pieces
    }

    /// How many texts were read for their colours so far.
    #[must_use]
    pub fn reads(&self) -> u64 {
        self.parts.reads()
    }
}

/// Give the text from the last piece up to `end` the colour `colour`.
fn push(pieces: &mut Vec<(Range<usize>, Rgb)>, end: usize, colour: Rgb) {
    let start = pieces.last().map_or(0, |(range, _)| range.end);
    if end > start {
        pieces.push((start..end, colour));
    }
}

/// `pieces` split at the bounds of `marks`, each piece inside one underlined
/// in the colour of the first that holds it.
fn underline(pieces: Vec<(Range<usize>, Rgb)>, marks: &[Mark], palette: &Palette) -> Vec<Piece> {
    let mut cuts: Vec<usize> = marks
        .iter()
        .flat_map(|(at, _)| [at.start, at.end])
        .collect();
    cuts.sort_unstable();
    let mut cuts = cuts.into_iter().peekable();
    let mut split = Vec::with_capacity(pieces.len());
    for (range, colour) in pieces {
        let mut start = range.start;
        while let Some(cut) = cuts.next_if(|&cut| cut < range.end) {
            if cut > start {
                split.push((start..cut, colour));
                start = cut;
            }
        }
        split.push((start..range.end, colour));
    }
    let under = |piece: &Range<usize>| {
        let holds = |(at, _): &&Mark| at.start <= piece.start && piece.end <= at.end;
        (marks.iter().find(holds)).map(|(_, severity)| palette.underline(*severity))
    };
    (split.into_iter())
        .map(|(range, colour)| {
            let line = under(&range);
            (range, colour, line)
        })
        .collect()
}

#[cfg(test)]
#[path = "source_colours_tests.rs"]
mod source_colours_tests;
