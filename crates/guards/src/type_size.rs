//! How large one type may grow, rationed two ways under one guard.
//!
//! The size ratchet caps a file and cannot see a type, so a type that absorbs
//! a subsystem grows past it in two shapes: it gains fields ([`fields`]: a
//! struct with 30 or more fields carries a signed count), or it spreads its
//! inherent impls over more files ([`spread`]: in a crate over 20,000
//! production lines, no type's impls may span more files than one signed
//! ceiling). Each measure keeps its own baseline, budget and `--tighten`, so
//! neither can pay for the other's growth; [`check`] reports both.

pub mod fields;
pub(crate) mod lex;
pub mod spread;

use std::path::Path;

use crate::Finding;

/// Every field-count and impl-spread finding across the repository.
pub fn check(root: &Path) -> Vec<Finding> {
    let mut findings = fields::check(root);
    findings.extend(spread::check(root));
    findings
}

/// Both measures' edit-time answer for one file.
pub fn check_file(root: &Path, relative: &str) -> Vec<Finding> {
    let mut findings = fields::check_file(root, relative);
    findings.extend(spread::check_file(root, relative));
    findings
}
