//! Direct egui painting in the UI crate's production code, rationed per file.
//!
//! The target shape is one painter: a headless builder emits
//! `quantick_appearance::scene::ScenePrim`s and `crates/ui-egui/src/scene_painter.rs`,
//! the single backend, blits them. Every other file that calls an egui
//! painter itself is a shape the painter migration still has to drain, and
//! the nearest precedent an agent copies. So each file's count may only
//! fall, and a file absent from the baseline must count zero.
//!
//! In `crates/ui-egui/src` production code, outside [`BACKEND`], it counts:
//!
//! - a call to one of [`PAINTER_METHODS`] whose receiver is painter-ish:
//!   an identifier `p` or one naming `painter` (`painter`, `self.painter`,
//!   `overlay_painter`); a call naming `painter` (`ui.painter()`,
//!   `ctx.layer_painter(id)`, `ui.painter_at(rect)`); `with_clip_rect`,
//!   `with_layer_id` or `clone` on a painter-ish receiver; or a name the
//!   same file binds to one, by `let` or as a parameter typed `Painter`.
//!   The receiver is what keeps a widget's `ui.add(..)` or a slider's
//!   `.text(..)` out of the count; bindings are per file, not per scope;
//! - a call to one of [`MESH_METHODS`], on any receiver: only an egui mesh
//!   has them;
//! - a path or struct literal through one of [`SHAPE_TYPES`] qualified by
//!   `egui::` or `epaint::` (`egui::Shape::convex_polygon`,
//!   `egui::epaint::Vertex { .. }`), unless it sits inside the arguments of a
//!   painter call already counted. The qualifier is what keeps
//!   `quantick_appearance::scene::Mesh`, the headless mesh, out.
//!
//! Production code is [`window_reach::production`]: comments and literal
//! contents blanked, test files skipped, items under a bare `#[cfg(test)]`
//! blanked. The heuristic is lexical: a painter reached under a name no
//! binding in the same file types or assigns (a field declared in another
//! file, an untyped closure argument) is not seen, nor is a shape built
//! through an unqualified `use egui::Shape`, and the count is a floor, not a
//! census.
//!
//! Each file's count must stay at its own entry in [`BASELINE_FILE`], on the
//! shared [`Policy`], with the slack at zero: a count that falls is a finding
//! until `--tighten` writes the new ceiling.

use std::fs;
use std::path::Path;

use crate::Finding;
use crate::error::GuardError;
use crate::ratchet::{Policy, Unmeasured, complete_total};
use crate::size;
use crate::type_size::lex;
use crate::window_reach::{self, closing, is_ident, skip_space, words};

/// One ceiling per file and the budget over them.
pub const BASELINE_FILE: &str = crate::guard_manifest::MANIFEST_FILE;

/// The tree the calls are counted in.
const SOURCE: &str = "crates/ui-egui/src";

/// The one file allowed to paint: it blits every `ScenePrim`.
pub const BACKEND: &str = "crates/ui-egui/src/scene_painter.rs";

/// Painter methods that draw a primitive, add or replace a shape, or draw
/// laid-out text.
const PAINTER_METHODS: [&str; 17] = [
    "rect_filled",
    "rect_stroke",
    "rect",
    "line_segment",
    "line",
    "hline",
    "vline",
    "arrow",
    "circle_filled",
    "circle_stroke",
    "circle",
    "galley",
    "galley_with_override_text_color",
    "text",
    "add",
    "extend",
    "set",
];

/// Methods that return a painter from a painter.
const PAINTER_RETURNING: [&str; 3] = ["with_clip_rect", "with_layer_id", "clone"];

/// The vertex and triangle pushes of an egui mesh.
const MESH_METHODS: [&str; 4] = [
    "colored_vertex",
    "add_triangle",
    "add_colored_rect",
    "add_rect_with_uv",
];

/// The epaint shapes a file builds when it paints around the painter.
const SHAPE_TYPES: [&str; 11] = [
    "Shape",
    "PathShape",
    "RectShape",
    "CircleShape",
    "EllipseShape",
    "TextShape",
    "QuadraticBezierShape",
    "CubicBezierShape",
    "Mesh",
    "Vertex",
    "Tessellator",
];

/// What the guard asks for when a file paints more directly.
pub const REMEDY: &str = "A file in crates/ui-egui calls an egui painter directly past its signed \
    ceiling. Custom painting goes through quantick_appearance::scene::ScenePrim: a headless \
    builder emits the prims and crates/ui-egui/src/scene_painter.rs, the one backend, blits \
    them, as crates/ui-egui/src/pane/render_registry/axes.rs does with scene_painter::paint. \
    Emit prims instead of calling the painter. A deliberate raise is a new file in \
    crates/guards/raises/direct-paint--<branch>.txt, `<path> +N` and `!budget +N` \
    with a comment saying why, never an edit to the baseline. A count that fell needs no \
    argument: `cargo run -p quantick-guards -- --tighten` writes the new ceiling.";

/// What the guard asks for when the budget sits above the ceilings.
pub const BUDGET_SLACK_REMEDY: &str = "The direct-paint ceilings fell and the !budget has not \
    caught up. Nothing has to be argued: `cargo run -p quantick-guards -- --tighten` writes the \
    new total, and only ever downward.";

/// What the guard asks for when the baseline itself cannot be read as data.
pub const BASELINE_REMEDY: &str = "The [direct-paint] section of crates/guards/manifest.txt could not be read as \
    data, so direct painting was not checked. Every line is blank, a `#` comment, the one \
    `!budget <count>` directive, or `<path> <count>`. Fix the line the finding names.";

/// What the guard asks for when the tree could not be scanned whole.
pub const UNMEASURED_REMEDY: &str = "Direct painting could not be counted: a path under \
    crates/ui-egui/src could not be listed, read or decoded. Fix the path the finding names. \
    Until then the guard is not reporting a clean tree; it is reporting that it could not look.";

/// This guard's ratchet: the shared mechanism, with this guard's wording.
pub const POLICY: Policy = Policy {
    baseline_file: BASELINE_FILE,
    section: "direct-paint",
    // Zero: a file with no entry may not paint directly at all.
    threshold: 0,
    // Zero both ways: a migrated call that comes back is a precedent.
    slack: 0,
    budget_slack: 0,
    budget_headroom: 0,
    unit: "direct painter calls",
    remedy: REMEDY,
    budget_remedy: REMEDY,
    budget_slack_remedy: BUDGET_SLACK_REMEDY,
    baseline_remedy: BASELINE_REMEDY,
};

/// Whether a workspace-relative path is a file this guard counts.
fn counted(relative: &str) -> bool {
    relative.starts_with(SOURCE)
        && relative != BACKEND
        && size::tracked(relative)
        && !lex::is_test_file(relative)
}

/// The direct painter calls in one file's production view.
pub fn calls_of(source: &str) -> usize {
    hits(&window_reach::production(source)).len()
}

/// Where each direct painter call in a production view starts, unordered.
fn hits(text: &[u8]) -> Vec<usize> {
    let bound = painter_names(text);
    let mut spans = Vec::new();
    let mut found = Vec::new();
    for (dot, name, open) in method_calls(text) {
        if MESH_METHODS.contains(&name) {
            found.push(dot);
        } else if PAINTER_METHODS.contains(&name) && painterish(text, dot, &bound) {
            found.push(dot);
            spans.push((open, closing(text, open).unwrap_or(text.len())));
        }
    }
    let inside = |at: usize| spans.iter().any(|(from, to)| *from < at && at < *to);
    found.extend(
        SHAPE_TYPES
            .iter()
            .flat_map(|name| words(text, name).map(move |at| (at, *name)))
            .filter(|(at, name)| !inside(*at) && shape_path(text, *at, name))
            .map(|(at, _)| at),
    );
    found
}

/// Every `.name(` in `text`: the dot, the method name and its `(`.
fn method_calls(text: &[u8]) -> impl Iterator<Item = (usize, &str, usize)> {
    (1..text.len()).filter_map(move |dot| {
        if text[dot] != b'.' || text[dot - 1] == b'.' {
            return None;
        }
        let start = skip_space(text, dot + 1);
        if !text
            .get(start)
            .is_some_and(|b| b.is_ascii_alphabetic() || *b == b'_')
        {
            return None;
        }
        let end = start + text[start..].iter().take_while(|b| is_ident(**b)).count();
        let open = skip_space(text, end);
        if text.get(open) != Some(&b'(') {
            return None;
        }
        Some((dot, std::str::from_utf8(&text[start..end]).ok()?, open))
    })
}

/// `at` moved back over whitespace.
fn skip_back(text: &[u8], mut at: usize) -> usize {
    while at > 0 && text[at - 1].is_ascii_whitespace() {
        at -= 1;
    }
    at
}

/// The identifier ending just before `end`, after whitespace, and where it
/// starts.
fn ident_before(text: &[u8], end: usize) -> (usize, &str) {
    let end = skip_back(text, end);
    let start = end
        - text[..end]
            .iter()
            .rev()
            .take_while(|b| is_ident(**b))
            .count();
    (start, std::str::from_utf8(&text[start..end]).unwrap_or(""))
}

/// Whether the expression ending just before `end` is painter-ish, as the
/// module documentation defines it.
fn painterish(text: &[u8], end: usize, bound: &[String]) -> bool {
    let at = skip_back(text, end);
    if at > 0 && text[at - 1] == b')' {
        let Some(open) = opening(text, at - 1) else {
            return false;
        };
        let (start, name) = ident_before(text, open);
        if name.contains("painter") {
            return true;
        }
        let receiver = skip_back(text, start);
        return PAINTER_RETURNING.contains(&name)
            && receiver > 0
            && text[receiver - 1] == b'.'
            && painterish(text, receiver - 1, bound);
    }
    let (_, name) = ident_before(text, at);
    name == "p" || name.contains("painter") || bound.iter().any(|known| known == name)
}

/// The `(` opening the `)` at `close`.
fn opening(text: &[u8], close: usize) -> Option<usize> {
    let mut depth = 0usize;
    for at in (0..=close).rev() {
        match text[at] {
            b')' => depth += 1,
            b'(' => {
                depth -= 1;
                if depth == 0 {
                    return Some(at);
                }
            }
            _ => {}
        }
    }
    None
}

/// Every name this file binds to a painter, in source order: a parameter,
/// field or `let` typed `Painter`, by reference or not, then each `let name =`
/// a painter-ish expression.
fn painter_names(text: &[u8]) -> Vec<String> {
    let mut bound: Vec<String> = Vec::new();
    for at in words(text, "Painter") {
        let mut before = skip_back(text, at);
        loop {
            let (start, word) = ident_before(text, before);
            if before >= 2 && &text[before - 2..before] == b"::" {
                before = skip_back(text, ident_before(text, before - 2).0);
            } else if before > 0 && text[before - 1] == b'&' {
                before = skip_back(text, before - 1);
            } else if word == "mut" {
                before = skip_back(text, start);
            } else if !word.is_empty() && start > 0 && text[start - 1] == b'\'' {
                // A lifetime.
                before = skip_back(text, start - 1);
            } else {
                break;
            }
        }
        let typed =
            before > 0 && text[before - 1] == b':' && (before < 2 || text[before - 2] != b':');
        if typed {
            bound.push(ident_before(text, before - 1).1.to_owned());
        }
    }
    for at in words(text, "let") {
        let mut start = skip_space(text, at + 3);
        if text[start..].starts_with(b"mut") && text.get(start + 3).is_some_and(|b| !is_ident(*b)) {
            start = skip_space(text, start + 3);
        }
        let end = start + text[start..].iter().take_while(|b| is_ident(**b)).count();
        if end == start || text.get(skip_space(text, end)) != Some(&b'=') {
            continue;
        }
        if statement_end(text, end).is_some_and(|semi| painterish(text, semi, &bound)) {
            bound.push(String::from_utf8_lossy(&text[start..end]).into_owned());
        }
    }
    bound
}

/// The `;` ending the statement that runs from `from`, at bracket depth zero.
fn statement_end(text: &[u8], from: usize) -> Option<usize> {
    let mut depth = 0usize;
    for (offset, byte) in text[from..].iter().enumerate() {
        match byte {
            b'(' | b'[' | b'{' => depth += 1,
            b')' | b']' | b'}' => {
                if depth == 0 {
                    return None;
                }
                depth -= 1;
            }
            b';' if depth == 0 => return Some(from + offset),
            _ => {}
        }
    }
    None
}

/// Whether the shape type at `at` is an `egui::` or `epaint::` path into a
/// constructor, variant or struct literal, and not a return type.
fn shape_path(text: &[u8], at: usize, name: &str) -> bool {
    let after = skip_space(text, at + name.len());
    if !(text[after..].starts_with(b"::") || text.get(after) == Some(&b'{')) {
        return false;
    }
    if at < 2 || &text[at - 2..at] != b"::" {
        return false;
    }
    let (mut start, qualifier) = ident_before(text, at - 2);
    if !matches!(qualifier, "egui" | "epaint") {
        return false;
    }
    while start >= 2 && &text[start - 2..start] == b"::" {
        start = ident_before(text, start - 2).0;
    }
    let start = skip_back(text, start);
    !(start >= 2 && &text[start - 2..start] == b"->")
}

/// Each counted file under `crates/ui-egui/src` with its count, sorted.
pub fn counts(root: &Path) -> Result<Vec<(String, usize)>, Unmeasured> {
    let (mut found, mut missed) = (Vec::new(), Vec::new());
    // A missing source tree is a scan that failed, never a count of zero.
    window_reach::files(root, SOURCE, &mut found, &mut missed);
    let mut counts = Vec::new();
    for path in found.into_iter().filter(|path| counted(path)) {
        match fs::read(root.join(&path)).map(String::from_utf8) {
            Ok(Ok(source)) => counts.push((path, calls_of(&source))),
            Ok(Err(_)) => missed.push(format!("  {path}: does not decode as UTF-8")),
            Err(e) => missed.push(format!("  {path}: could not be read: {e}")),
        }
    }
    if missed.is_empty() {
        Ok(counts)
    } else {
        Err(Unmeasured { missed })
    }
}

/// Every direct painter call in `crates/ui-egui/src`, summed.
pub fn measured(root: &Path) -> Result<usize, Unmeasured> {
    complete_total(&counts(root)?, &[])
}

/// Every way the tree and the recorded ceilings disagree.
pub fn check(root: &Path) -> Vec<Finding> {
    let recorded = match POLICY.baseline(root) {
        Ok(recorded) => recorded,
        Err(problem) => return vec![POLICY.unparsed(&problem)],
    };
    let counts = match counts(root) {
        Ok(counts) => counts,
        Err(unmeasured) => {
            return vec![Finding::new(format!("  {unmeasured}"), UNMEASURED_REMEDY)];
        }
    };
    let seen = |path: &str| counts.iter().any(|(counted, _)| counted == path);
    POLICY.against(&recorded, &counts, 0, &seen)
}

/// The edit-time question: one counted file against its own ceiling, or the
/// whole check for an edit to the baseline or its raises.
pub fn check_file(root: &Path, relative: &str) -> Vec<Finding> {
    if POLICY.owns(relative) {
        return check(root);
    }
    if !counted(relative) {
        return Vec::new();
    }
    let recorded = match POLICY.baseline(root) {
        Ok(recorded) => recorded,
        Err(problem) => return vec![POLICY.unparsed(&problem)],
    };
    match fs::read(root.join(relative)).map(String::from_utf8) {
        Ok(Ok(source)) => POLICY
            .verdict(recorded.entry(relative), relative, calls_of(&source))
            .into_iter()
            .collect(),
        // A deleted file's entry is the whole check's to call stale.
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Vec::new(),
        _ => vec![Finding::new(
            format!("  {relative}: could not be read as UTF-8"),
            UNMEASURED_REMEDY,
        )],
    }
}

/// Lower each ceiling to its file's count, and the budget with them.
pub fn tighten(root: &Path) -> Result<Vec<String>, GuardError> {
    let counts =
        counts(root).map_err(|unmeasured| GuardError::unmeasured("direct-paint", unmeasured))?;
    POLICY.tighten(root, &counts, 0)
}

#[cfg(test)]
mod tests;
