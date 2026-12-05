//! The units a file below the density cut is charged by, and the names that
//! make a unit UI code.
//!
//! Lexical, over [`size::production_source`](crate::size::production_source),
//! which is rustfmt-shaped; that shape is what this relies on.
//!
//! - A top-level item starts on a column-0 line that is not blank, an
//!   attribute, a comment or a closer (`}`, `)`, `]`, `>`); the blank, attribute
//!   and comment lines directly above it belong to it. It ends on that line
//!   when the line ends in `;` or `}` with balanced braces; otherwise at the
//!   next column-0 closer that ends in `;` or `}`, with column-0 `where`,
//!   `{` and other closers (`) -> T {`) continuing it. A column-0 line of any
//!   other kind ends it on its last line before, which is also where a
//!   multi-line string with column-0 text cuts an item short.
//! - A column-0 `impl`, `trait` or inline `mod` block splits one level in:
//!   its members are the items at exactly four spaces, by the same rule, and
//!   its header and closing brace form one more unit. A header naming the UI
//!   (`impl egui::Widget for X`) makes the whole block UI.
//!
//! The UI names are the headless guard's UI toolkit (`egui`, `eframe`, asked
//! through [`super::names_ui`]) plus every name a production `use` rooted at
//! one of them binds: the leaf or its `as` alias, the parent segment for
//! `self`, nothing for `_`. A glob import from the toolkit makes every line a
//! UI line, since any bare name in the file may be the toolkit's.

use std::collections::BTreeSet;
use std::ops::Range;

use crate::headless;

/// Production lines charged when every unit is judged on its own: the lines
/// of each unit that names no UI identifier.
/// `named` is [`ui_flags`] of the same lines.
pub fn charged_lines(production: &[&str], named: &[bool]) -> usize {
    let names = |range: &Range<usize>| named[range.clone()].iter().any(|named| *named);
    units(production)
        .iter()
        .map(|unit| {
            let head_names = unit
                .span
                .clone()
                .filter(|line| !unit.members.iter().any(|member| member.contains(line)))
                .any(|line| named[line]);
            if head_names {
                return 0;
            }
            let ui_members: usize = unit
                .members
                .iter()
                .filter(|member| names(member))
                .map(ExactSizeIterator::len)
                .sum();
            unit.span.len() - ui_members
        })
        .sum()
}

/// One flag per production line: whether it names a UI identifier.
pub fn ui_flags(production: &[&str]) -> Vec<bool> {
    UiNames::of(production).flags(production)
}

/// What one file's production source calls the UI toolkit, beyond the
/// toolkit's own crate names.
#[derive(Default)]
struct UiNames {
    imported: BTreeSet<String>,
    glob: bool,
}

impl UiNames {
    /// Every name the file's `use` statements rooted at the toolkit bind.
    fn of(production: &[&str]) -> Self {
        let mut names = Self::default();
        let mut statement: Option<String> = None;
        for line in production {
            let code = headless::without_comments(line);
            match statement.as_mut() {
                Some(text) => {
                    text.push(' ');
                    text.push_str(code);
                }
                None => match use_body(code) {
                    Some(body) => statement = Some(body.to_owned()),
                    None => continue,
                },
            }
            if let Some(text) = statement.take_if(|text| text.contains(';')) {
                let body = text.split(';').next().unwrap_or_default();
                names.bind_use(&tokens(body));
            }
        }
        names
    }

    fn bind_use(&mut self, tokens: &[&str]) {
        let root = tokens.iter().find(|token| **token != "::");
        if root.is_some_and(|root| super::names_ui(&[*root])) {
            bind(tokens, &mut 0, None, self);
        }
    }

    /// One flag per production line: whether it names a UI identifier.
    fn flags(&self, production: &[&str]) -> Vec<bool> {
        production
            .iter()
            .map(|line| {
                self.glob
                    || super::names_ui(&[*line])
                    || headless::code_identifiers(line)
                        .iter()
                        .any(|identifier| self.imported.contains(*identifier))
            })
            .collect()
    }
}

/// The path after `use`, if this line of code opens a `use` statement.
fn use_body(code: &str) -> Option<&str> {
    let mut rest = code.trim_start();
    if let Some(after) = rest.strip_prefix("pub") {
        let after = after.trim_start();
        rest = match after.strip_prefix('(') {
            Some(scoped) => scoped.split_once(')')?.1.trim_start(),
            None => after,
        };
    }
    rest.strip_prefix("use ")
}

/// A `use` body as identifiers, `::`, braces, commas and `*`.
fn tokens(text: &str) -> Vec<&str> {
    let bytes = text.as_bytes();
    let mut out = Vec::new();
    let mut at = 0;
    while at < bytes.len() {
        let start = at;
        while at < bytes.len() && (bytes[at].is_ascii_alphanumeric() || bytes[at] == b'_') {
            at += 1;
        }
        if at > start {
            out.push(&text[start..at]);
        } else if bytes[at..].starts_with(b"::") {
            out.push("::");
            at += 2;
        } else {
            if matches!(bytes[at], b'{' | b'}' | b',' | b'*') {
                out.push(&text[at..=at]);
            }
            at += 1;
        }
    }
    out
}

/// Bind the names one use tree introduces, from `tokens[*at]` on.
fn bind<'a>(tokens: &[&'a str], at: &mut usize, parent: Option<&'a str>, names: &mut UiNames) {
    let mut last = parent;
    while let Some(&token) = tokens.get(*at) {
        *at += 1;
        match token {
            "::" => {}
            "{" => {
                while tokens.get(*at).is_some_and(|token| *token != "}") {
                    bind(tokens, at, last, names);
                    if tokens.get(*at) == Some(&",") {
                        *at += 1;
                    }
                }
                *at += 1;
                return;
            }
            "*" => {
                names.glob = true;
                return;
            }
            name if name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_') => {
                if name != "self" {
                    last = Some(name);
                }
                if tokens.get(*at) != Some(&"::") {
                    break;
                }
            }
            _ => return,
        }
    }
    if tokens.get(*at) == Some(&"as") {
        if let Some(alias) = tokens.get(*at + 1).filter(|alias| **alias != "_") {
            names.imported.insert((*alias).to_owned());
        }
        *at += 2;
    } else if let Some(name) = last {
        names.imported.insert(name.to_owned());
    }
}

/// One charged unit: its lines, and for a block the members inside them.
struct Unit {
    span: Range<usize>,
    members: Vec<Range<usize>>,
}

fn units(lines: &[&str]) -> Vec<Unit> {
    split(lines, 0..lines.len(), "")
        .into_iter()
        .map(|span| {
            let members = block_body(lines, &span)
                .map(|body| split(lines, body, "    "))
                .unwrap_or_default();
            Unit { span, members }
        })
        .collect()
}

/// `range` cut into consecutive units at `indent`; every line lands in one.
fn split(lines: &[&str], range: Range<usize>, indent: &str) -> Vec<Range<usize>> {
    let mut units = Vec::new();
    let mut start = range.start;
    let mut at = range.start;
    while at < range.end {
        let trimmed = lines[at].trim();
        let level = at_level(lines[at], indent);
        if trimmed.is_empty()
            || trimmed.starts_with("//")
            || level.is_some_and(|c| c.starts_with('#'))
        {
            at += 1;
            continue;
        }
        at = match level {
            Some(code) if !is_closer(code) => item_end(lines, at, range.end, indent) + 1,
            // A stray line: deeper than the level, or a closer with no
            // opener. Its own unit, so it is still counted.
            _ => at + 1,
        };
        units.push(start..at);
        start = at;
    }
    if start < range.end {
        units.push(start..range.end);
    }
    units
}

/// The line, past `indent`, when it starts exactly at that indent.
fn at_level<'a>(line: &'a str, indent: &str) -> Option<&'a str> {
    line.strip_prefix(indent)
        .filter(|rest| rest.chars().next().is_some_and(|c| !c.is_whitespace()))
}

fn is_closer(code: &str) -> bool {
    code.starts_with(['}', ')', ']', '>'])
}

/// The last line of the item starting at `first`.
fn item_end(lines: &[&str], first: usize, end: usize, indent: &str) -> usize {
    let opening = headless::without_comments(lines[first]).trim_end();
    if opening.ends_with([';', '}']) && opening.matches('{').count() == opening.matches('}').count()
    {
        return first;
    }
    let mut last = first;
    for (at, line) in lines.iter().enumerate().take(end).skip(first + 1) {
        let Some(code) = at_level(line, indent) else {
            if !line.trim().is_empty() {
                last = at;
            }
            continue;
        };
        let code = headless::without_comments(code).trim_end();
        if is_closer(code) {
            if code.ends_with([';', '}']) {
                return at;
            }
        } else if !(code.starts_with("where") || code == "{") {
            return last;
        }
        last = at;
    }
    last
}

/// The member lines of a column-0 `impl`, `trait` or `mod` block: between
/// the header's opening brace and the closing column-0 brace.
fn block_body(lines: &[&str], span: &Range<usize>) -> Option<Range<usize>> {
    let header = span.clone().find(|line| {
        at_level(lines[*line], "")
            .is_some_and(|code| !code.starts_with('#') && !code.starts_with("//"))
    })?;
    let keyword = headless::code_identifiers(lines[header])
        .into_iter()
        .find(|token| !matches!(*token, "pub" | "crate" | "super" | "self" | "in" | "unsafe"))?;
    if !matches!(keyword, "impl" | "trait" | "mod") {
        return None;
    }
    let opened = (header..span.end).find(|line| {
        headless::without_comments(lines[*line])
            .trim_end()
            .ends_with('{')
    })?;
    let close = span.end - 1;
    (opened < close && lines[close].starts_with('}')).then_some(opened + 1..close)
}
