//! What the source editor's own keys do to the text: Enter keeps the indent,
//! `}` closes a level, Tab and Shift+Tab move lines by one, Ctrl+/ comments.
//!
//! Contract: the shell maps its key events to [`EditKey`], hands the text over
//! with its lines ended by `\n`, and paints the answer. Positions count
//! characters, never bytes. Any other key stays the text field's.

/// One level of indentation; a tab is never typed.
const LEVEL: usize = 4;
const COMMENT: &str = "//";
/// The longest source that is coloured, in bytes. The whole text is coloured
/// again on the frame of each edit, at about 13 ms a KiB, and the charts wait.
const MAX_COLOURED_BYTES: usize = 8 * 1024;

/// The language to colour script `id` in, by its extension; none for a source
/// too long to colour while it is typed.
#[must_use]
pub fn colour_language<'a>(id: &'a str, source: &str) -> &'a str {
    let extension = id.rsplit_once('.').map_or("", |(_, extension)| extension);
    if source.len() > MAX_COLOURED_BYTES {
        ""
    } else {
        extension
    }
}

/// A key this editor answers instead of the text field.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EditKey {
    Enter,
    /// `}` as typed.
    CloseBrace,
    /// Tab.
    Indent,
    /// Shift+Tab.
    Outdent,
    /// Ctrl+/.
    ToggleComment,
}

impl EditKey {
    /// The key a chord is here, by the pressed key's name. With Ctrl held,
    /// Enter is Run's.
    #[must_use]
    pub fn chord(name: &str, shift: bool, ctrl: bool, alt: bool) -> Option<Self> {
        match name {
            "Tab" if shift => Some(Self::Outdent),
            "Tab" => Some(Self::Indent),
            "Enter" if !ctrl && !alt => Some(Self::Enter),
            "/" | "Slash" if ctrl => Some(Self::ToggleComment),
            _ => None,
        }
    }
}

/// Where the selection starts and where its cursor is, in characters; equal
/// for a bare cursor.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Selection {
    pub anchor: usize,
    pub cursor: usize,
}

/// Splits a frame's `events` so that keys and typing keep their order: the
/// leading keys of this editor, answered now, with `events` left holding what
/// the text field reads next, and the events after its next key, for the
/// frame after.
pub fn take_keys<E>(
    events: &mut Vec<E>,
    key: impl Fn(&E) -> Option<EditKey>,
) -> (Vec<EditKey>, Vec<E>) {
    let keys: Vec<_> = events.iter().map_while(&key).collect();
    events.drain(..keys.len());
    let next = events.iter().position(|event| key(event).is_some());
    let later = next.map_or_else(Vec::new, |next| events.split_off(next));
    (keys, later)
}

/// Replace `removed` characters at `at` with `added`.
struct Change {
    at: usize,
    removed: usize,
    added: String,
}

/// Apply `keys` to `text` in order. The states a text field's undo keeps, one
/// step a key: the one before the first change, then the one after each. None
/// when no key changes anything.
pub fn press_all(text: &str, selection: Selection, keys: &[EditKey]) -> Vec<(Selection, String)> {
    let mut states = vec![(selection, text.to_owned())];
    for key in keys {
        let mut next = states[states.len() - 1].clone();
        if let Some(moved) = press(&mut next.1, next.0, *key) {
            next.0 = moved;
            states.push(next);
        }
    }
    if states.len() == 1 {
        states.clear();
    }
    states
}

/// Apply `key` to `text`; the selection after it, or `None` when the key
/// changes nothing here.
fn press(text: &mut String, selection: Selection, key: EditKey) -> Option<Selection> {
    let chars: Vec<char> = text.chars().collect();
    let anchor = selection.anchor.min(chars.len());
    let cursor = selection.cursor.min(chars.len());
    let (low, high) = (anchor.min(cursor), anchor.max(cursor));
    let changes = match key {
        EditKey::Enter => vec![replace(low, high, new_line(&chars, low))],
        EditKey::CloseBrace => vec![close_brace(&chars, low, high)],
        EditKey::Indent if low == high => {
            let column = width(&chars[line_start(&chars, low)..low]);
            vec![replace(low, high, spaces(LEVEL - column % LEVEL))]
        }
        EditKey::Indent => indent(&chars, low, high),
        EditKey::Outdent => outdent(&chars, low, high),
        EditKey::ToggleComment => toggle_comment(&chars, low, high),
    };
    if changes.is_empty() {
        return None;
    }
    let mut edited = String::with_capacity(text.len() + changes.len() * LEVEL);
    let mut from = 0;
    for change in &changes {
        edited.extend(&chars[from..change.at]);
        edited.push_str(&change.added);
        from = change.at + change.removed;
    }
    edited.extend(&chars[from..]);
    *text = edited;
    // The start of a selection stays before what is added there, so the lines
    // moved stay selected whole; a bare cursor goes after it.
    let moved = |at| shifted(&changes, at, low != high && at == low);
    Some(match key {
        EditKey::Enter | EditKey::CloseBrace => {
            let end = shifted(&changes, high, false);
            Selection {
                anchor: end,
                cursor: end,
            }
        }
        _ => Selection {
            anchor: moved(anchor),
            cursor: moved(cursor),
        },
    })
}

fn replace(low: usize, high: usize, added: String) -> Change {
    Change {
        at: low,
        removed: high - low,
        added,
    }
}

/// Where the character position `at` is once `changes`, in order, are made.
fn shifted(changes: &[Change], at: usize, stays_before: bool) -> usize {
    let mut moved = at;
    for change in changes {
        if change.at > at || (change.at == at && stays_before) {
            break;
        }
        let gone = change.removed.min(at - change.at);
        moved = moved - gone + change.added.chars().count();
    }
    moved
}

fn spaces(count: usize) -> String {
    " ".repeat(count)
}

fn is_indent(c: char) -> bool {
    c == ' ' || c == '\t'
}

/// The columns `chars` take; a tab already in the file goes to the next level.
fn width(chars: &[char]) -> usize {
    let add = |column, c: &char| match c {
        '\t' => column - column % LEVEL + LEVEL,
        _ => column + 1,
    };
    chars.iter().fold(0, add)
}

fn line_start(chars: &[char], at: usize) -> usize {
    let before = chars[..at].iter().rposition(|c| *c == '\n');
    before.map_or(0, |end| end + 1)
}

/// How many characters the indentation at the start of `line` has.
fn indent_len(line: &[char]) -> usize {
    line.iter().take_while(|c| is_indent(**c)).count()
}

fn blank(line: &[char]) -> bool {
    line.iter().all(|c| c.is_whitespace())
}

/// The lines the selection touches, each with where it starts. One it only
/// reaches the start of is not touched.
fn lines(chars: &[char], low: usize, high: usize) -> Vec<(usize, &[char])> {
    let last = if high > low && chars[high - 1] == '\n' {
        high - 1
    } else {
        high
    };
    let mut start = line_start(chars, low);
    let mut touched = Vec::new();
    while start <= last {
        let length = chars[start..].iter().take_while(|c| **c != '\n').count();
        touched.push((start, &chars[start..start + length]));
        start += length + 1;
    }
    touched
}

/// A line break with the indent of the line cut at `at`, one level deeper
/// after an opening bracket.
fn new_line(chars: &[char], at: usize) -> String {
    let line = &chars[line_start(chars, at)..at];
    let mut added = String::from("\n");
    added.extend(&line[..indent_len(line)]);
    let last = line.iter().rfind(|c| !c.is_whitespace());
    if matches!(last, Some('{' | '(' | '[')) {
        added.push_str(&spaces(LEVEL));
    }
    added
}

fn close_brace(chars: &[char], low: usize, high: usize) -> Change {
    let line = &chars[line_start(chars, low)..low];
    let gone = if blank(line) { level_len(line) } else { 0 };
    replace(low - gone, high, "}".to_owned())
}

/// How many characters at the end of `indent` one level is: back to the
/// column where the level before it ends.
fn level_len(indent: &[char]) -> usize {
    let target = width(indent).saturating_sub(1) / LEVEL * LEVEL;
    let kept = (0..=indent.len()).rfind(|kept| width(&indent[..*kept]) <= target);
    indent.len() - kept.unwrap_or(0)
}

fn indent(chars: &[char], low: usize, high: usize) -> Vec<Change> {
    let touched = lines(chars, low, high).into_iter();
    let filled = touched.filter(|(_, line)| !line.is_empty());
    let deeper = |(start, line): (usize, &[char])| {
        let deep = indent_len(line);
        let missing = LEVEL - width(&line[..deep]) % LEVEL;
        let at = start + deep;
        replace(at, at, spaces(missing))
    };
    filled.map(deeper).collect()
}

fn outdent(chars: &[char], low: usize, high: usize) -> Vec<Change> {
    let touched = lines(chars, low, high).into_iter();
    let indented = touched.filter(|(_, line)| indent_len(line) > 0);
    let shallower = |(start, line): (usize, &[char])| {
        let end = indent_len(line);
        let gone = level_len(&line[..end]);
        replace(start + end - gone, start + end, String::new())
    };
    indented.map(shallower).collect()
}

/// Comments the touched lines out at their shallowest indent, or back in when
/// each one that is not blank is a comment already.
fn toggle_comment(chars: &[char], low: usize, high: usize) -> Vec<Change> {
    let touched = lines(chars, low, high);
    let all_blank = touched.iter().all(|(_, line)| blank(line));
    let chosen: Vec<_> = (touched.into_iter())
        .filter(|(_, line)| all_blank || !blank(line))
        .map(|(start, line)| (start, line, indent_len(line)))
        .collect();
    let marked = |line: &[char], at: usize| line[at..].starts_with(&['/', '/']);
    if chosen.iter().all(|(_, line, deep)| marked(line, *deep)) {
        let uncomment = |(start, line, deep): (usize, &[char], usize)| {
            let after = deep + COMMENT.len();
            let end = after + usize::from(line.get(after) == Some(&' '));
            replace(start + deep, start + end, String::new())
        };
        return chosen.into_iter().map(uncomment).collect();
    }
    let column = chosen.iter().map(|(.., deep)| *deep).min().unwrap_or(0);
    let comment = |(start, ..): (usize, &[char], usize)| {
        replace(start + column, start + column, format!("{COMMENT} "))
    };
    chosen.into_iter().map(comment).collect()
}

#[cfg(test)]
#[path = "code_edit_tests.rs"]
mod code_edit_tests;
