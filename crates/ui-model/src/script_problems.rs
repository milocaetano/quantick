//! The problems a check of the open script found: the rows the panel lists
//! under its source, the spans it underlines and what hovering one says.
//!
//! Contract: the editor keeps the [`Problems`] of its last current check. The
//! shell lists [`Problems::rows`], selects [`Problems::caret`] when a row is
//! clicked and [`Problems::jump`] on F8 or Shift+F8, underlines
//! [`Problems::marks`] and shows [`Problems::hover`] under the pointer. Spans
//! index the text that was checked, so a newer text has no marks, while the
//! rows stay until the next check ends.

use std::ops::Range;

use quantick_script_lint::{Diagnostic, Severity};

/// What one check found beside its load error: the lint's findings, and the
/// line the load error names.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Found {
    pub lint: Vec<Diagnostic>,
    pub error_line: Option<u32>,
}

/// An underlined span: the bytes of the checked text, and how bad it is.
pub type Mark = (Range<usize>, Severity);

/// One row of the list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Row {
    pub error: bool,
    /// `line:column message`, or the load error as the engine words it.
    pub text: String,
    /// The characters a click selects.
    chars: Option<Range<usize>>,
}

/// Which way [`Problems::jump`] goes: F8 and Shift+F8 in the editor.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Step {
    Next,
    Previous,
}

/// The problems of one checked text.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Problems {
    text: String,
    rows: Vec<Row>,
    /// One per lint finding, in the order of its row.
    marks: Vec<Mark>,
    messages: Vec<String>,
}

impl Problems {
    /// The problems of `text`: the lint's findings first, then the load
    /// `error`, at the line `found` names for it.
    #[must_use]
    pub fn new(text: &str, found: Found, error: Option<&str>) -> Self {
        let lines = Lines::new(text);
        // A lint error at the load error's line is the same mistake: it is
        // listed once.
        let repeated = (found.lint.iter()).any(|finding| {
            finding.severity == Severity::Error && Some(finding.line) == found.error_line
        });
        let mut problems = Self {
            text: text.to_owned(),
            ..Self::default()
        };
        for finding in found.lint {
            let (bytes, chars) = lines.span(&finding);
            problems.rows.push(Row {
                error: finding.severity == Severity::Error,
                text: format!("{}:{} {}", finding.line, finding.column, finding.message),
                chars: Some(chars),
            });
            problems.marks.push((bytes, finding.severity));
            problems.messages.push(finding.message);
        }
        if let Some(error) = error.filter(|_| !repeated) {
            let start = found.error_line.map(|line| lines.at(line, 1).1);
            problems.rows.push(Row {
                error: true,
                text: error.to_owned(),
                chars: start.map(|start| start..start),
            });
        }
        problems
    }

    #[must_use]
    pub fn rows(&self) -> &[Row] {
        &self.rows
    }

    /// The characters of `text` that clicking row `row` selects, kept inside
    /// it when the text changed since the check.
    #[must_use]
    pub fn caret(&self, row: usize, text: &str) -> Option<Range<usize>> {
        let chars = self.rows.get(row)?.chars.clone()?;
        let last = text.chars().count();
        Some(chars.start.min(last)..chars.end.min(last))
    }

    /// The characters of `text` the next or previous finding after the caret
    /// at character `at` selects, wrapping past the last or the first; none
    /// with no finding to go to.
    #[must_use]
    pub fn jump(&self, text: &str, at: usize, step: Step) -> Option<Range<usize>> {
        let mut spans: Vec<_> = (0..self.rows.len())
            .filter_map(|row| self.caret(row, text))
            .collect();
        spans.sort_by_key(|span| (span.start, span.end));
        let found = match step {
            Step::Next => spans.iter().find(|span| span.start > at),
            Step::Previous => spans.iter().rev().find(|span| span.start < at),
        };
        let wrapped = match step {
            Step::Next => spans.first(),
            Step::Previous => spans.last(),
        };
        found.or(wrapped).cloned()
    }

    /// The spans to underline in `text`: none unless it is the text checked.
    #[must_use]
    pub fn marks(&self, text: &str) -> &[Mark] {
        if text == self.text { &self.marks } else { &[] }
    }

    /// What the finding under character `at` of `text` says: nothing past
    /// a line's end.
    #[must_use]
    pub fn hover(&self, text: &str, at: usize) -> Option<&str> {
        if text != self.text || text.chars().nth(at).is_none_or(|c| c == '\n') {
            return None;
        }
        let mut lint = self.rows.iter().zip(&self.messages);
        let found = lint.find(|(row, _)| row.chars.as_ref().is_some_and(|c| c.contains(&at)));
        found.map(|(_, message)| message.as_str())
    }

    /// How many errors and warnings there are, as the footer opens with it.
    #[must_use]
    pub fn summary(&self) -> Option<String> {
        let errors = self.rows.iter().filter(|row| row.error).count();
        let warnings = self.rows.len() - errors;
        let count = |n: usize, what: &str| match n {
            0 => None,
            1 => Some(format!("1 {what}")),
            n => Some(format!("{n} {what}s")),
        };
        let parts: Vec<_> = [count(errors, "error"), count(warnings, "warning")]
            .into_iter()
            .flatten()
            .collect();
        (!parts.is_empty()).then(|| format!("{}.", parts.join(", ")))
    }
}

/// Lines and columns of one text, to its bytes and characters.
struct Lines<'a> {
    text: &'a str,
    /// The byte and the character each line starts at.
    starts: Vec<(usize, usize)>,
}

impl<'a> Lines<'a> {
    fn new(text: &'a str) -> Self {
        let mut starts = vec![(0, 0)];
        for (chars, (byte, c)) in text.char_indices().enumerate() {
            if c == '\n' {
                starts.push((byte + 1, chars + 1));
            }
        }
        Self { text, starts }
    }

    /// The byte and the character at 1-based `line` and `column`, which
    /// counts characters; past a line's end, its end.
    fn at(&self, line: u32, column: u32) -> (usize, usize) {
        let index = usize::try_from(line.saturating_sub(1)).unwrap_or(usize::MAX);
        let Some(&(byte, chars)) = self.starts.get(index) else {
            return (self.text.len(), self.text.chars().count());
        };
        let rest = &self.text[byte..];
        let rest = &rest[..rest.find('\n').unwrap_or(rest.len())];
        // The checker counts no column for a byte order mark.
        let mark = usize::from(index == 0 && rest.starts_with('\u{feff}'));
        let skip = mark + usize::try_from(column.saturating_sub(1)).unwrap_or(usize::MAX);
        match rest.char_indices().nth(skip) {
            Some((offset, _)) => (byte + offset, chars + skip),
            None => (byte + rest.len(), chars + rest.chars().count()),
        }
    }

    /// The bytes and characters `finding` covers: one character at least
    /// when its line has one.
    fn span(&self, finding: &Diagnostic) -> (Range<usize>, Range<usize>) {
        let (mut start, mut end) = (
            self.at(finding.line, finding.column),
            self.at(finding.end_line, finding.end_column),
        );
        if end <= start {
            end = start;
            if let Some(next) = self.text[end.0..].chars().next().filter(|&c| c != '\n') {
                end = (end.0 + next.len_utf8(), end.1 + 1);
            } else if let Some(before) = self.text[..start.0].chars().next_back()
                && before != '\n'
            {
                start = (start.0 - before.len_utf8(), start.1 - 1);
            }
        }
        (start.0..end.0, start.1..end.1)
    }
}

#[cfg(test)]
#[path = "script_problems_tests.rs"]
mod script_problems_tests;
