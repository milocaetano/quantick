//! What each part of a script is, for an editor to colour: a keyword, a
//! string, a comment and so on, by the parser's own tokens.
//!
//! The parser answers no token of a script it gives up on, which is most of
//! the time while someone types. [`Colours`] then keeps what it read last
//! outside the edit, moved with the text.

use std::ops::Range;

use oxc_allocator::Allocator;
use oxc_parser::Kind;
use oxc_parser::config::TokensParserConfig;

use crate::{MAX_BYTES, STRICT, label, on_deep_stack, parser};

/// What a part of a script is.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Class {
    Keyword,
    /// Also a template's text, up to and past each `${}`.
    String,
    Number,
    Comment,
    Identifier,
    Punctuation,
    Regex,
}

impl Class {
    /// A name after a dot is a property, whatever word it is.
    fn of(kind: Kind, after_dot: bool) -> Self {
        match kind {
            Kind::Str
            | Kind::NoSubstitutionTemplate
            | Kind::TemplateHead
            | Kind::TemplateMiddle
            | Kind::TemplateTail => Self::String,
            Kind::RegExp => Self::Regex,
            Kind::PrivateIdentifier => Self::Identifier,
            kind if kind.is_number() => Self::Number,
            kind if kind.is_identifier_name() => {
                let word = kind.is_reserved_keyword()
                    || kind.is_strict_mode_contextual_keyword()
                    || matches!(kind, Kind::Async | Kind::Of);
                if word && !after_dot {
                    Self::Keyword
                } else {
                    Self::Identifier
                }
            }
            _ => Self::Punctuation,
        }
    }
}

/// One coloured part: the bytes it covers and what it is.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Span {
    pub range: Range<usize>,
    pub class: Class,
}

/// The parts of one script while it is edited. They are in order, never
/// overlap, and start and end between characters.
#[derive(Debug, Default)]
pub struct Colours {
    source: String,
    spans: Vec<Span>,
    reads: u64,
}

impl Colours {
    /// The parts of `source`, read again only when it is not the text of the
    /// call before. A source longer than [`MAX_BYTES`] has none.
    pub fn follow(&mut self, source: &str) -> &[Span] {
        if source != self.source {
            self.reads += 1;
            let (mut spans, read_to) = if source.len() > MAX_BYTES {
                (Vec::new(), source.len())
            } else {
                on_deep_stack(|| read(source)).unwrap_or_default()
            };
            if read_to < source.len() {
                let kept = moved(&self.source, &self.spans, source).into_iter();
                spans.extend(kept.filter_map(|mut span| {
                    span.range.start = span.range.start.max(read_to);
                    (!span.range.is_empty()).then_some(span)
                }));
            }
            self.spans = spans;
            source.clone_into(&mut self.source);
        }
        &self.spans
    }

    /// How many texts were read so far.
    #[must_use]
    pub fn reads(&self) -> u64 {
        self.reads
    }
}

/// The parts of `source` and how far they were read. Where the parser gives
/// up, what stands before the top-level line it stopped at is read alone.
fn read(source: &str) -> (Vec<Span>, usize) {
    parse(source).unwrap_or_else(|stopped| {
        let cut = top_level_line(&source[..stopped]);
        parse(&source[..cut]).unwrap_or_default()
    })
}

/// The parts of `source` and how far they go: all of it, or up to a string
/// that never closes. `Err` is where the parser gave up.
fn parse(source: &str) -> Result<(Vec<Span>, usize), usize> {
    let text = format!("{STRICT}{source}");
    let allocator = Allocator::default();
    let parsed = parser(&allocator, &text)
        .with_config(TokensParserConfig)
        .parse();
    let inside = |at: u32| (at as usize).saturating_sub(STRICT.len());
    if parsed.fatal_error {
        let furthest = parsed.diagnostics.iter().map(|error| label(error).0).max();
        let stopped = furthest.unwrap_or(0).saturating_sub(STRICT.len());
        return Err(source.floor_char_boundary(stopped));
    }
    let mut spans = Vec::with_capacity(parsed.tokens.len());
    let mut after_dot = false;
    for token in &parsed.tokens {
        spans.push(Span {
            range: inside(token.start())..inside(token.end()),
            class: Class::of(token.kind(), after_dot),
        });
        after_dot = matches!(token.kind(), Kind::Dot | Kind::QuestionDot);
    }
    spans.extend(parsed.program.comments.iter().map(|comment| Span {
        range: inside(comment.span.start)..inside(comment.span.end),
        class: Class::Comment,
    }));
    spans.sort_by_key(|span| span.range.start);
    // The strict mode line before the script is not the trader's text.
    spans.retain(|span| !span.range.is_empty());
    let end = spans.last().map_or(0, |span| span.range.end);
    let whole = source[end..].trim().is_empty();
    Ok((spans, if whole { source.len() } else { end }))
}

/// Where the last line of `text` that starts a top-level statement starts: one
/// that is not indented and does not begin by closing a bracket.
fn top_level_line(text: &str) -> usize {
    let starts = |line: &str| {
        let first = line.chars().next();
        first.is_some_and(|c| !c.is_whitespace() && !matches!(c, '}' | ')' | ']'))
    };
    let mut from = text.len();
    for line in text.split_inclusive('\n').rev() {
        from -= line.len();
        if starts(line) {
            return from;
        }
    }
    0
}

/// `spans` of `old` where the same text stands in `new`. A part typed inside
/// of, or a line comment typed at the end of, takes the new text too.
fn moved(old: &str, spans: &[Span], new: &str) -> Vec<Span> {
    let same = |(a, b): &(char, char)| a == b;
    let start: usize = (old.chars().zip(new.chars()))
        .take_while(same)
        .map(|(c, _)| c.len_utf8())
        .sum();
    let after: usize = (old[start..].chars().rev())
        .zip(new[start..].chars().rev())
        .take_while(same)
        .map(|(c, _)| c.len_utf8())
        .sum();
    let (old_end, new_end) = (old.len() - after, new.len() - after);
    let one_line = !new[start..new_end].contains('\n');
    let mut kept = Vec::with_capacity(spans.len() + 1);
    for span in spans {
        let Range {
            start: from,
            end: to,
        } = span.range;
        let mut keep = |range: Range<usize>| {
            if !range.is_empty() {
                let class = span.class;
                kept.push(Span { range, class });
            }
        };
        let line_comment = span.class == Class::Comment && old[from..].starts_with("//");
        let grows = from < start && one_line && (to > old_end || (line_comment && to == old_end));
        if grows {
            keep(from..to - old_end + new_end);
        } else {
            keep(from..to.min(start));
            keep(from.max(old_end) + new_end - old_end..to.max(old_end) + new_end - old_end);
        }
    }
    kept
}

#[cfg(test)]
#[path = "colours_tests.rs"]
mod colours_tests;
