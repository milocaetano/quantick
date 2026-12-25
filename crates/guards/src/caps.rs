//! Recorded caps, once, for every guard that holds a count under a number.
//!
//! A cap is one `<name> <count>` line in the guard's manifest section. A count
//! over its cap fails; a count that fell asks for nothing. Each guard measures
//! its own tree and hands the counts here, so the parser and the wording of a
//! finding exist once.

use std::path::Path;

use crate::Finding;
use crate::error::{GuardError, Unmeasured};
use crate::guard_manifest::{MANIFEST_FILE, read_section};

/// Lines of a section another reader owns: the `!shape` declarations of
/// [`crate::extension_boundary`]. Only these, so a typo still fails as a
/// malformed cap rather than vanishing.
pub const SHAPE_DIRECTIVE: &str = "!shape";

/// What follows `name` on a manifest line opening with it and whitespace.
pub fn directive<'a>(line: &'a str, name: &str) -> Option<&'a str> {
    let rest = line.trim_start().strip_prefix(name)?;
    rest.starts_with(char::is_whitespace)
        .then(|| rest.trim_start())
}

/// One recorded cap.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Cap {
    /// What is counted: a path, a type or a token.
    pub name: String,
    /// The highest count that passes.
    pub count: usize,
}

/// One guard's caps: where they are recorded and how a finding words them.
pub struct Policy {
    /// The `[section]` of the manifest.
    pub section: &'static str,
    /// What is being counted, as it reads inside a finding.
    pub unit: &'static str,
    /// What the guard asks for when a count is over its cap.
    pub remedy: &'static str,
    /// What it asks for when the section cannot be read as data.
    pub section_remedy: &'static str,
}

impl Policy {
    /// Every cap of the section, in file order. Comments, blank lines and
    /// [`SHAPE_DIRECTIVE`] lines are skipped; anything else must be
    /// `<name> <count>`, each name once, because a typo silently dropping a
    /// cap would leave its count unguarded and looking green.
    pub fn read(&self, root: &Path) -> Result<Vec<Cap>, GuardError> {
        let mut caps: Vec<Cap> = Vec::new();
        for line in read_section(root, MANIFEST_FILE, self.section)? {
            let at = format!("{MANIFEST_FILE}:{}", line.line + 1);
            let content = line.raw.split('#').next().unwrap_or("").trim();
            if content.is_empty() || directive(&line.raw, SHAPE_DIRECTIVE).is_some() {
                continue;
            }
            let (name, count) = content
                .rsplit_once(char::is_whitespace)
                .ok_or_else(|| GuardError::located(&at, "expected `<name> <count>`"))?;
            let count = count
                .parse::<usize>()
                .map_err(|e| GuardError::located(&at, format!("`{count}` is not a count: {e}")))?;
            let name = name.trim().to_owned();
            if caps.iter().any(|cap| cap.name == name) {
                return Err(GuardError::located(
                    &at,
                    format!("`{name}` is already recorded above — only one cap can be enforced"),
                ));
            }
            caps.push(Cap { name, count });
        }
        Ok(caps)
    }

    /// The finding for a section that would not read.
    pub fn unread(&self, problem: &GuardError) -> Finding {
        Finding::new(format!("  {problem}"), self.section_remedy)
    }

    /// How one count stands against its cap: over it, or above zero with none.
    pub fn verdict(&self, caps: &[Cap], name: &str, actual: usize) -> Option<Finding> {
        let unit = self.unit;
        let line = match caps.iter().find(|cap| cap.name == name) {
            Some(cap) if actual > cap.count => format!(
                "  {name}: {actual} {unit}, cap {} (+{})",
                cap.count,
                actual - cap.count
            ),
            None if actual > 0 => format!(
                "  {name}: {actual} {unit}, and no cap in [{}] of {MANIFEST_FILE}",
                self.section
            ),
            _ => return None,
        };
        Some(Finding::new(line, self.remedy))
    }

    /// Every count against its cap, and every cap that names nothing counted.
    pub fn against(&self, caps: &[Cap], counts: &[(String, usize)]) -> Vec<Finding> {
        let unknown = caps
            .iter()
            .filter(|cap| !counts.iter().any(|(name, _)| *name == cap.name))
            .map(|cap| {
                let line = format!(
                    "  {}: a cap in [{}] of {MANIFEST_FILE} for nothing this guard counts",
                    cap.name, self.section
                );
                Finding::new(line, self.section_remedy)
            });
        counts
            .iter()
            .filter_map(|(name, actual)| self.verdict(caps, name, *actual))
            .chain(unknown)
            .collect()
    }

    /// The whole check of a guard with the one cap `name`, which must be
    /// recorded: a total that could not be taken, a section that would not
    /// read, a missing cap, or [`Policy::against`].
    pub fn check_one(
        &self,
        root: &Path,
        name: &str,
        measured: Result<usize, Unmeasured>,
        unmeasured_remedy: &'static str,
    ) -> Vec<Finding> {
        let total = match measured {
            Ok(total) => total,
            Err(unmeasured) => {
                return vec![Finding::new(format!("  {unmeasured}"), unmeasured_remedy)];
            }
        };
        match self.read(root) {
            Err(problem) => vec![self.unread(&problem)],
            Ok(caps) if !caps.iter().any(|cap| cap.name == name) => {
                let line = format!(
                    "  {MANIFEST_FILE}: no `{name}` cap in [{}] — the total is {total}, and \
                     nothing caps it",
                    self.section
                );
                vec![Finding::new(line, self.section_remedy)]
            }
            Ok(caps) => self.against(&caps, &[(name.to_owned(), total)]),
        }
    }
}

#[cfg(test)]
#[path = "caps_tests.rs"]
mod caps_tests;
