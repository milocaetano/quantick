//! Single hand-parsed manifest for all guard baselines, allowlists and exemptions.
//!
//! All ratchet ceilings (`[app-lines]`, `[cycle]`, ...) and signed exception
//! lists (`[durable-write]`, `[headless]`, `[single-consumer]`) live in
//! [`MANIFEST_FILE`] under `[section]` headers. Branch-local ratchet deltas
//! live in [`RAISES_DIR`] as flat `<policy>--<branch>.txt` files.

use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

use crate::error::GuardError;

/// The single manifest holding every guard baseline and allowlist.
pub const MANIFEST_FILE: &str = "crates/guards/manifest.txt";

/// The single directory holding branch-local ratchet raise/cut files,
/// named `<policy>--<branch>.txt`.
pub const RAISES_DIR: &str = "crates/guards/raises";

/// Every ratchet policy section name accepted as a `<policy>--<branch>.txt`
/// prefix in [`RAISES_DIR`].
pub const RATCHET_SECTIONS: &[&str] = &[
    "app-lines",
    "app-ui-free",
    "context",
    "cycle",
    "direct-paint",
    "extension-boundary",
    "impl-spread",
    "struct-width",
    "ui-handler-mentions",
    "ui-test-files",
    "ui-test-lines",
    "window-reach",
];

/// One line inside a manifest section, carrying its 0-based line index in the
/// manifest file so diagnostics report exact file:line locations.
#[derive(Debug, Clone)]
pub struct SectionLine {
    pub line: usize,
    pub raw: String,
}

/// Parse a `[section]` header line, returning the section name when present.
pub fn section_header(raw: &str) -> Option<&str> {
    let trimmed = raw.trim();
    let inner = trimmed.strip_prefix('[')?.strip_suffix(']')?;
    (!inner.is_empty() && !inner.chars().any(char::is_whitespace)).then_some(inner)
}

/// Read the lines belonging to `[section]` from `file` under `root`.
///
/// When `section` is empty, returns every line in `file` (for standalone unit
/// test fixtures). Refuses duplicate `[section]` headers and non-comment lines
/// before the first header.
pub fn read_section(
    root: &Path,
    file: &str,
    section: &str,
) -> Result<Vec<SectionLine>, GuardError> {
    let path = root.join(file);
    let text = fs::read_to_string(&path).map_err(|e| GuardError::unreadable(path.display(), e))?;
    if section.is_empty() {
        return Ok(text
            .lines()
            .enumerate()
            .map(|(line, raw)| SectionLine {
                line,
                raw: raw.to_owned(),
            })
            .collect());
    }
    let mut seen = BTreeMap::<String, usize>::new();
    let mut current: Option<String> = None;
    let mut out = Vec::new();
    for (idx, raw) in text.lines().enumerate() {
        if let Some(name) = section_header(raw) {
            if let Some(first) = seen.insert(name.to_owned(), idx + 1) {
                return Err(GuardError::located(
                    format!("{file}:{}", idx + 1),
                    format!("duplicate section `[{name}]` — first declared on line {first}"),
                ));
            }
            current = Some(name.to_owned());
            continue;
        }
        if current.is_none() {
            let trimmed = raw.trim();
            if !trimmed.is_empty() && !trimmed.starts_with('#') {
                return Err(GuardError::located(
                    format!("{file}:{}", idx + 1),
                    "entry before the first `[section]` header",
                ));
            }
            continue;
        }
        if current.as_deref() == Some(section) {
            out.push(SectionLine {
                line: idx,
                raw: raw.to_owned(),
            });
        }
    }
    if !seen.contains_key(section) {
        return Err(GuardError::located(
            file,
            format!("missing section `[{section}]`"),
        ));
    }
    Ok(out)
}

/// Rewrite the bodies of the named `[section]` blocks in `file` under `root`,
/// preserving all other sections and file-level header comments verbatim.
pub fn rewrite_sections(
    root: &Path,
    file: &str,
    updates: &BTreeMap<String, String>,
) -> Result<(), GuardError> {
    let path = root.join(file);
    let text = fs::read_to_string(&path).map_err(|e| GuardError::unreadable(path.display(), e))?;
    let mut out = String::with_capacity(text.len());
    let mut current: Option<String> = None;
    let mut skipping = false;
    for raw in text.lines() {
        if let Some(name) = section_header(raw) {
            out.push_str(raw);
            out.push('\n');
            current = Some(name.to_owned());
            if let Some(body) = updates.get(name) {
                out.push_str(body);
                if !body.ends_with('\n') && !body.is_empty() {
                    out.push('\n');
                }
                skipping = true;
            } else {
                skipping = false;
            }
            continue;
        }
        if skipping && current.is_some() {
            continue;
        }
        out.push_str(raw);
        out.push('\n');
    }
    fs::write(&path, out).map_err(|e| GuardError::unwritable(path.display(), e))
}

/// Create or replace a single `[section]` in `file` under `root` (preserving
/// any other sections already present in `file`).
pub fn write_section(root: &Path, file: &str, section: &str, body: &str) -> Result<(), GuardError> {
    let path = root.join(file);
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|e| GuardError::unwritable(parent.display(), e))?;
    }
    let existing = fs::read_to_string(&path).unwrap_or_default();
    let mut out = String::with_capacity(existing.len() + body.len() + section.len() + 8);
    let mut found = false;
    let mut skipping = false;
    for raw in existing.lines() {
        if let Some(name) = section_header(raw) {
            if name == section {
                found = true;
                skipping = true;
                out.push_str(raw);
                out.push('\n');
                out.push_str(body);
                if !body.is_empty() && !body.ends_with('\n') {
                    out.push('\n');
                }
                continue;
            }
            skipping = false;
        }
        if !skipping {
            out.push_str(raw);
            out.push('\n');
        }
    }
    if !found {
        out.push_str(&format!("[{section}]\n{body}"));
        if !body.is_empty() && !body.ends_with('\n') {
            out.push('\n');
        }
    }
    fs::write(&path, out).map_err(|e| GuardError::unwritable(path.display(), e))
}
