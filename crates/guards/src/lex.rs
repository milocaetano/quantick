//! The masked view the lexical guards take of a Rust file: comments and
//! literal contents blanked to spaces, newlines kept, so a banned word in a
//! comment or a string is never a finding. [`is_test_file`] says which files
//! every guard counts as test code; [`production`] also blanks `#[cfg(test)]`
//! items, and [`production_lines`] drops the lines they fill.

use std::ops::Range;

/// `is_test_file`: a file only tests compile — under a `tests` directory, or a
/// `tests.rs` or `*_tests.rs` sidecar. The one answer every guard uses.
///
/// A `*_tests` directory alone is not enough: nothing stops a production module
/// from living in one, so its files carry the suffix themselves.
pub(crate) fn is_test_file(relative: &str) -> bool {
    let parts: Vec<&str> = relative.split('/').collect();
    let Some((name, dirs)) = parts.split_last() else {
        return false;
    };
    dirs.contains(&"tests") || *name == "tests.rs" || name.ends_with("_tests.rs")
}

/// `is_ident_char`: what Python's `str.isalnum()` or `_` accepts.
fn is_ident_char(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

fn starts_with(text: &[char], at: usize, needle: &str) -> bool {
    needle
        .chars()
        .enumerate()
        .all(|(offset, expected)| text.get(at + offset) == Some(&expected))
}

/// `str.find` for one character.
fn find(text: &[char], needle: char, from: usize) -> Option<usize> {
    text.get(from..)?
        .iter()
        .position(|c| *c == needle)
        .map(|offset| from + offset)
}

/// Every character in `from..to` except a newline, as a space.
fn blank(out: &mut [char], from: usize, to: usize) {
    let to = to.min(out.len());
    for c in &mut out[from.min(to)..to] {
        if *c != '\n' {
            *c = ' ';
        }
    }
}

/// `raw_start`: for a raw string opening at `at` (`r"`, `r#"`, `br#"`,
/// `cr"`), its content start and hash count.
fn raw_start(source: &[char], at: usize) -> Option<(usize, usize)> {
    let mut index = at;
    if matches!(source[index], 'b' | 'c') {
        index += 1;
    }
    if source.get(index) != Some(&'r') {
        return None;
    }
    index += 1;
    let mut hashes = 0;
    while source.get(index) == Some(&'#') {
        hashes += 1;
        index += 1;
    }
    (source.get(index) == Some(&'"')).then_some((index + 1, hashes))
}

/// `mask`: comments and literal contents blanked to spaces, newlines kept.
pub(crate) fn mask(source: &[char]) -> Vec<char> {
    blanked(source, true)
}

/// `source` with its comments alone blanked, for a guard that reads literals.
pub(crate) fn without_comments(source: &str) -> String {
    let source: Vec<char> = source.chars().collect();
    blanked(&source, false).into_iter().collect()
}

fn blanked(source: &[char], literals: bool) -> Vec<char> {
    let n = source.len();
    let mut out = source.to_vec();
    let mut at = 0;
    let blank_literal = |out: &mut [char], from: usize, to: usize| {
        if literals {
            blank(out, from, to);
        }
    };
    while at < n {
        let c = source[at];
        let starts_word = at == 0 || !is_ident_char(source[at - 1]);
        let next_is = |offset: usize, want: char| source.get(at + offset) == Some(&want);
        if starts_with(source, at, "//") {
            let end = find(source, '\n', at).unwrap_or(n);
            blank(&mut out, at, end);
            at = end;
        } else if starts_with(source, at, "/*") {
            let (mut depth, mut end) = (1, at + 2);
            while end < n && depth > 0 {
                if starts_with(source, end, "/*") {
                    depth += 1;
                    end += 2;
                } else if starts_with(source, end, "*/") {
                    depth -= 1;
                    end += 2;
                } else {
                    end += 1;
                }
            }
            blank(&mut out, at, end);
            at = end;
        } else if let Some((start, hashes)) = (matches!(c, 'r' | 'b' | 'c') && starts_word)
            .then(|| raw_start(source, at))
            .flatten()
        {
            let end = (start..n)
                .find(|from| {
                    source[*from] == '"' && (1..=hashes).all(|k| source.get(from + k) == Some(&'#'))
                })
                .unwrap_or(n);
            blank_literal(&mut out, start, end);
            at = end + 1 + hashes;
        } else if c == '"' || (matches!(c, 'b' | 'c') && starts_word && next_is(1, '"')) {
            let start = if c == '"' { at + 1 } else { at + 2 };
            let mut end = start;
            while end < n && source[end] != '"' {
                end += if source[end] == '\\' { 2 } else { 1 };
            }
            blank_literal(&mut out, start, end);
            at = end + 1;
        } else if c == '\'' || (c == 'b' && starts_word && next_is(1, '\'')) {
            let open = if c == '\'' { at + 1 } else { at + 2 };
            if open < n && source[open] == '\\' {
                let close = find(source, '\'', open + 2).unwrap_or(n);
                blank_literal(&mut out, open, close);
                at = close + 1;
            } else if open + 1 < n && source[open + 1] == '\'' {
                blank_literal(&mut out, open, open + 1);
                at = open + 2;
            } else {
                // A lifetime or a loop label.
                at = open;
            }
        } else {
            at += 1;
        }
    }
    out
}

/// The items a bare `#[cfg(test)]` may stand on: blanking one of these
/// removes test code, while a field, argument or statement under the same
/// attribute stays counted rather than risk hiding what follows it.
const ITEMS: [&str; 12] = [
    "mod",
    "fn",
    "impl",
    "struct",
    "enum",
    "use",
    "const",
    "static",
    "type",
    "trait",
    "unsafe",
    "macro_rules",
];

/// One file as bytes, comments and literal contents blanked, newlines kept.
fn masked(source: &str) -> Vec<u8> {
    let source: Vec<char> = source.replace("\r\n", "\n").chars().collect();
    let masked: String = mask(&source).into_iter().collect();
    masked.into_bytes()
}

/// One file's production view as bytes: comments and literal contents
/// blanked, then every item under a bare `#[cfg(test)]`, newlines kept.
pub(crate) fn production(source: &str) -> Vec<u8> {
    let mut text = masked(source);
    for item in test_items(&text) {
        for byte in &mut text[item] {
            if *byte != b'\n' {
                *byte = b' ';
            }
        }
    }
    text
}

/// The lines of a file that hold more than items under a bare `#[cfg(test)]`,
/// numbered from 1 and as written: for a guard that reads the literals
/// [`production`] blanks. A line an item shares with other code is kept whole.
pub(crate) fn production_lines(source: &str) -> Vec<(usize, &str)> {
    let text = masked(source);
    let items = test_items(&text);
    let mut start = 0;
    let mut kept = Vec::new();
    for ((index, line), code) in source.lines().enumerate().zip(text.split(|b| *b == b'\n')) {
        let span = start..start + code.len();
        start = span.end + 1;
        let inside = |at: usize| items.iter().any(|item| item.contains(&at));
        let touched = items
            .iter()
            .any(|item| item.start < span.end.max(span.start + 1) && span.start < item.end);
        if !touched
            || span
                .zip(code)
                .any(|(at, b)| !b.is_ascii_whitespace() && !inside(at))
        {
            kept.push((index + 1, line));
        }
    }
    kept
}

/// Every item under a bare `#[cfg(test)]` in a [`masked`] file, attribute
/// included, in order.
fn test_items(text: &[u8]) -> Vec<Range<usize>> {
    let mut items = Vec::new();
    let mut from = 0;
    while let Some(at) = find_bytes(text, b"#[", from) {
        from = at + 2;
        let Some(end) = closing_bracket(text, at + 1) else {
            continue;
        };
        let inner: String = String::from_utf8_lossy(&text[at + 2..end])
            .chars()
            .filter(|c| !c.is_whitespace())
            .collect();
        if inner != "cfg(test)" {
            continue;
        }
        if let Some(item_end) = item_end(text, end + 1) {
            items.push(at..item_end + 1);
            from = item_end + 1;
        }
    }
    items
}

fn find_bytes(text: &[u8], needle: &[u8], from: usize) -> Option<usize> {
    text.get(from..)?
        .windows(needle.len())
        .position(|window| window == needle)
        .map(|offset| from + offset)
}

/// The `]` closing the attribute bracket opened at `open`.
pub(crate) fn closing_bracket(text: &[u8], open: usize) -> Option<usize> {
    let mut depth = 0usize;
    for (offset, byte) in text[open..].iter().enumerate() {
        match byte {
            b'[' => depth += 1,
            b']' => {
                depth -= 1;
                if depth == 0 {
                    return Some(open + offset);
                }
            }
            _ => {}
        }
    }
    None
}

/// The last byte of the item starting after an attribute at `from`, if it
/// is one of [`ITEMS`]: further attributes and a visibility are skipped, and
/// the item ends at its body's closing brace or its `;`.
fn item_end(text: &[u8], from: usize) -> Option<usize> {
    let mut at = skip_space(text, from);
    while text[at..].starts_with(b"#[") {
        at = skip_space(text, closing_bracket(text, at + 1)? + 1);
    }
    if text[at..].starts_with(b"pub") && text.get(at + 3).is_some_and(|b| !is_ident(*b)) {
        at = skip_space(text, at + 3);
        if text.get(at) == Some(&b'(') {
            at = skip_space(text, closing(text, at)? + 1);
        }
    }
    let word_end = at + text[at..].iter().take_while(|b| is_ident(**b)).count();
    let word = std::str::from_utf8(&text[at..word_end]).ok()?;
    if !ITEMS.contains(&word) {
        return None;
    }
    let mut depth = 0usize;
    for (offset, byte) in text[word_end..].iter().enumerate() {
        match byte {
            b'(' | b'[' => depth += 1,
            b')' | b']' => depth = depth.saturating_sub(1),
            b';' if depth == 0 => return Some(word_end + offset),
            b'{' if depth == 0 => return closing(text, word_end + offset),
            _ => {}
        }
    }
    None
}

pub(crate) fn is_ident(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || byte == b'_'
}

/// Every offset where `word` stands as a whole word.
pub(crate) fn words<'a>(text: &'a [u8], word: &'a str) -> impl Iterator<Item = usize> + 'a {
    let needle = word.as_bytes();
    (0..text.len().saturating_sub(needle.len() - 1)).filter(move |&at| {
        text[at..].starts_with(needle)
            && (at == 0 || !is_ident(text[at - 1]))
            && text.get(at + needle.len()).is_none_or(|b| !is_ident(*b))
    })
}

/// The offset of the bracket closing the one opened at `open`.
pub(crate) fn closing(text: &[u8], open: usize) -> Option<usize> {
    let (opener, closer) = (
        text[open],
        match text[open] {
            b'{' => b'}',
            b'(' => b')',
            b'<' => b'>',
            _ => return None,
        },
    );
    let mut depth = 0usize;
    for (offset, byte) in text[open..].iter().enumerate() {
        if *byte == opener {
            depth += 1;
        } else if *byte == closer && !(closer == b'>' && text[open + offset - 1] == b'-') {
            depth -= 1;
            if depth == 0 {
                return Some(open + offset);
            }
        }
    }
    None
}

pub(crate) fn skip_space(text: &[u8], mut at: usize) -> usize {
    while text.get(at).is_some_and(u8::is_ascii_whitespace) {
        at += 1;
    }
    at
}

#[cfg(test)]
#[path = "lex_tests.rs"]
mod lex_tests;
