//! The colours of the source open in the script panel.
//!
//! Contract: the shell calls [`SourceColours::follow`] with the text it is
//! about to lay out and paints [`SourceColours::pieces`], which cover all of
//! that text. Nothing is read again until the text or the theme changes.

use std::ops::Range;

use quantick_indicators::script_runtime::ScriptLanguage;
use quantick_script_lint::{Class, Colours};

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
}

/// `base16-ocean.dark`, by Chris Kempson, as the default themes of
/// <https://github.com/trishume/syntect> carry it: the scopes `keyword`,
/// `string`, `constant.numeric`, `comment`, the foreground, `string.regexp`.
const DARK: Palette = Palette {
    keyword: [0xB4, 0x8E, 0xAD],
    string: [0xA3, 0xBE, 0x8C],
    number: [0xD0, 0x87, 0x70],
    comment: [0x65, 0x73, 0x7E],
    text: [0xC0, 0xC5, 0xCE],
    regex: [0x96, 0xB5, 0xB4],
};

/// `Solarized (light)`, by Ethan Schoonover, from the same default themes and
/// the same scopes.
const LIGHT: Palette = Palette {
    keyword: [0x85, 0x99, 0x00],
    string: [0x2A, 0xA1, 0x98],
    number: [0x6C, 0x71, 0xC4],
    comment: [0x93, 0xA1, 0xA1],
    text: [0x65, 0x7B, 0x83],
    regex: [0x2A, 0xA1, 0x98],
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
}

/// The colours of one text field's source, across frames.
#[derive(Debug, Default)]
pub struct SourceColours {
    /// The script, text and theme the pieces are of.
    seen: Option<(String, String, bool)>,
    parts: Colours,
    pieces: Vec<(Range<usize>, Rgb)>,
}

impl SourceColours {
    /// Colour `source`, the text of script `id`, for a dark or a light theme;
    /// whether the pieces changed. Only JavaScript has more than one colour.
    pub fn follow(&mut self, id: &str, source: &str, dark: bool) -> bool {
        let same = |(script, text, theme): &(String, String, bool)| {
            *theme == dark && script == id && text == source
        };
        if self.seen.as_ref().is_some_and(same) {
            return false;
        }
        if self.seen.as_ref().is_some_and(|(script, ..)| script != id) {
            self.parts = Colours::default();
        }
        let palette = if dark { &DARK } else { &LIGHT };
        let spans = match ScriptLanguage::of(id) {
            Some(ScriptLanguage::JavaScript) => self.parts.follow(source),
            _ => &[],
        };
        self.pieces.clear();
        for span in spans {
            let colour = palette.of(span.class);
            if colour != palette.text {
                push(&mut self.pieces, span.range.start, palette.text);
                push(&mut self.pieces, span.range.end, colour);
            }
        }
        push(&mut self.pieces, source.len(), palette.text);
        if self.pieces.is_empty() {
            // An empty field still takes a line's height from its one piece.
            self.pieces.push((0..0, palette.text));
        }
        self.seen = Some((id.to_owned(), source.to_owned(), dark));
        true
    }

    /// The bytes of each piece and its colour: in order, from the first byte
    /// of the text to its last.
    #[must_use]
    pub fn pieces(&self) -> &[(Range<usize>, Rgb)] {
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

#[cfg(test)]
#[path = "source_colours_tests.rs"]
mod source_colours_tests;
