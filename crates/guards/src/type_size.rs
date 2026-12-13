//! How large one type may grow, rationed two ways under one guard: its
//! fields ([`fields`]) and the files its inherent impls span ([`spread`]).
//! Each keeps its own baseline, budget and `--tighten`, so neither can pay
//! for the other's growth; [`check`] reports both.

pub mod fields;
pub(crate) mod lex;
pub mod spread;

use std::path::Path;

use crate::Finding;

/// The tree every struct and crate is taken from.
const SOURCE: &str = "crates/";

/// What the guard asks for when the tree could not be scanned whole.
pub const UNMEASURED_REMEDY: &str = "The struct widths or impl spreads could not be taken, so no \
    type was checked: a path under crates/ could not be listed, read or decoded. Fix the path the \
    finding names. Until then the guard is not reporting a clean tree; it is reporting that it \
    could not look.";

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
