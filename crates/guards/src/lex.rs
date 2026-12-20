//! The masked view the lexical guards take of a Rust file: comments and
//! literal contents blanked to spaces, newlines kept, so a banned word in a
//! comment or a string is never a finding. [`is_test_file`] says which files
//! those guards skip whole.

/// `is_test_file`: a file only tests compile — under a `tests` directory, a
/// `tests.rs` or `*_tests.rs` sidecar, or inside a `*_tests` directory.
pub(crate) fn is_test_file(relative: &str) -> bool {
    let parts: Vec<&str> = relative.split('/').collect();
    let Some((name, dirs)) = parts.split_last() else {
        return false;
    };
    dirs.contains(&"tests")
        || *name == "tests.rs"
        || name.ends_with("_tests.rs")
        || dirs.iter().any(|dir| dir.ends_with("_tests"))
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
    let n = source.len();
    let mut out = source.to_vec();
    let mut at = 0;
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
            blank(&mut out, start, end);
            at = end + 1 + hashes;
        } else if c == '"' || (matches!(c, 'b' | 'c') && starts_word && next_is(1, '"')) {
            let start = if c == '"' { at + 1 } else { at + 2 };
            let mut end = start;
            while end < n && source[end] != '"' {
                end += if source[end] == '\\' { 2 } else { 1 };
            }
            blank(&mut out, start, end);
            at = end + 1;
        } else if c == '\'' || (c == 'b' && starts_word && next_is(1, '\'')) {
            let open = if c == '\'' { at + 1 } else { at + 2 };
            if open < n && source[open] == '\\' {
                let close = find(source, '\'', open + 2).unwrap_or(n);
                blank(&mut out, open, close);
                at = close + 1;
            } else if open + 1 < n && source[open + 1] == '\'' {
                blank(&mut out, open, open + 1);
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

#[cfg(test)]
#[path = "lex_tests.rs"]
mod lex_tests;
