//! Signed exemption lists: one `<key> <reason>` per line.
//!
//! Several guards let a reviewed line in a data file stand a rule down for one
//! file or one crate, and every one of them has to refuse the same three
//! mistakes the same way: an exemption with no reason, a key the guard cannot
//! exempt, and a key listed twice. One reader, so a typo can never widen one
//! list while it would be refused in another.

use std::path::Path;

use crate::Finding;
use crate::error::GuardError;

/// One signed exemption.
pub struct Exemption {
    /// What is exempt: a workspace-relative path, a crate name.
    pub key: String,
    /// One-based line in the exemption file.
    pub line: usize,
}

/// Read `file` under `root`. Blank lines and `#` comments are skipped; every
/// other line is `<key> <reason>`. A malformed line is a finding carrying
/// `remedy` and no exemption. `invalid` names what is wrong with a key this
/// guard cannot exempt, or `None` for one it can.
///
/// With a `directive`, the file is a baseline shared with a ratchet: only
/// lines opening with it are exemptions, `<directive> <key> <reason>`, and
/// every other line is the ratchet's to parse.
///
/// An error only when the file itself cannot be read.
pub fn read(
    root: &Path,
    file: &str,
    section: Option<&str>,
    directive: Option<&str>,
    remedy: &'static str,
    invalid: &dyn Fn(&str) -> Option<String>,
) -> Result<(Vec<Exemption>, Vec<Finding>), GuardError> {
    let lines = crate::guard_manifest::read_section(root, file, section.unwrap_or(""))?;
    let mut found: Vec<Exemption> = Vec::new();
    let mut findings = Vec::new();
    for section_line in &lines {
        let line = section_line.line + 1;
        let raw = section_line.raw.as_str();
        let content = match directive {
            Some(name) => match crate::ratchet::directive(raw, name) {
                Some(rest) => rest,
                None => continue,
            },
            None => raw.trim(),
        };
        if content.is_empty() || content.starts_with('#') {
            continue;
        }
        let (key, reason) = content
            .split_once(char::is_whitespace)
            .unwrap_or((content, ""));
        let problem = if reason.trim().is_empty() {
            Some(format!("exempts {key} with no reason"))
        } else if let Some(problem) = invalid(key) {
            Some(problem)
        } else {
            found
                .iter()
                .find(|known| known.key == key)
                .map(|first| format!("{key} is already exempt on line {}", first.line))
        };
        match problem {
            Some(problem) => {
                findings.push(Finding::new(format!("  {file}:{line}: {problem}"), remedy))
            }
            None => found.push(Exemption {
                key: key.to_owned(),
                line,
            }),
        }
    }
    Ok((found, findings))
}
