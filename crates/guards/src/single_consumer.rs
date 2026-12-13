//! A crate that exactly one other crate links, signed for.
//!
//! Extracting code from `ui-egui` into its own crate is how the refactor sprints
//! scored the architecture, and a crate is only as good as the boundary it
//! draws. A crate whose one consumer is `ui-egui` is `ui-egui` with a manifest: it
//! moves the lines out of the trunk's count while nothing else in the
//! workspace can reuse it, and backtest and the bot — the other two consumers
//! `CLAUDE.md` promises — stay exactly as far from it as before. Crate count
//! is a proxy that can be gamed by splitting; a second consumer is the thing
//! the split was meant to buy.
//!
//! So a crate under `crates/` whose only consumer is one other workspace crate
//! fails, unless [`EXEMPTIONS_FILE`] carries a `<crate> <reason>` line for it.
//! The list is short on purpose and the teeth run both ways: an exemption for
//! a crate that gained a second consumer, lost its last one, or no longer
//! exists permits nothing and is itself a finding — delete the line.
//!
//! "Consumer" means a shipped dependency, as [`graph::consumers`] reads the
//! manifests: `[dependencies]` and its target-specific variants. A crate a
//! test links through `[dev-dependencies]` is not consumed by production code,
//! and counting it would let a one-line dev-dependency buy the exemption.
//!
//! There is no recorded count. Like the headless allowlist, every entry is an
//! argument somebody has to make again to add the next one.
//!
//! One case is the design rather than a split: a shell-layer crate
//! ([`graph::SHELL_LAYER`]) holds the shell's non-egui wiring, and its second
//! consumer is the next shell, which does not exist yet. It signs one line
//! saying so and is never folded back into `ui-egui`.

use std::path::Path;

use crate::error::GuardError;
use crate::exemption::{self, Exemption};
use crate::{Finding, graph};

/// The signed exemptions: `<crate> <reason>` per line.
pub const EXEMPTIONS_FILE: &str = "crates/guards/single-consumer-exemptions.txt";

/// What the guard asks for when a crate has one consumer and no exemption.
pub const REMEDY: &str = "A crate linked by exactly one other workspace crate is that crate with \
    a manifest: it moved lines without drawing a boundary anything else can reuse. Give it a \
    second shipped consumer (backtest, the bot, another domain crate), fold it back into its \
    consumer, or sign for it with one `<crate> <reason>` line in \
    crates/guards/single-consumer-exemptions.txt saying why one consumer is the design. A \
    shell-layer crate (`SHELL_LAYER` in crates/guards/src/graph.rs) that only `ui-egui` links is \
    that design, not a fold-back case: its second consumer is the next shell, so sign for it \
    with that reason.";

/// What the guard asks for when an exemption line is malformed or stale.
pub const EXEMPTION_REMEDY: &str = "Every line in crates/guards/single-consumer-exemptions.txt is \
    blank, a `#` comment, or `<crate> <reason>`: a directory under crates/ with exactly one \
    shipped consumer, and why. An exemption for a crate that is gone, or no longer has exactly \
    one consumer, permits nothing — delete the line.";

/// Read the exemptions. A malformed line is a finding and no exemption, so a
/// typo can never widen the list. Any key is accepted here; one that names no
/// single-consumer crate is reported stale by [`check`].
fn exemptions(root: &Path) -> Result<(Vec<Exemption>, Vec<Finding>), GuardError> {
    exemption::read(root, EXEMPTIONS_FILE, EXEMPTION_REMEDY, &|_| None)
}

/// Every crate with exactly one shipped consumer, with that consumer, sorted.
/// [`crate::report`] prints it row by row: the list is the finding, and a
/// crate signed for in the change that added it is named there, not only in
/// the exemption file's diff.
pub fn single_consumers(root: &Path) -> Vec<(String, String)> {
    graph::consumers(root)
        .into_iter()
        .filter_map(|(krate, by)| match by.as_slice() {
            [only] => Some((krate, only.clone())),
            _ => None,
        })
        .collect()
}

/// Every single-consumer crate without an exemption, and every exemption
/// that is malformed or permits nothing.
pub fn check(root: &Path) -> Vec<Finding> {
    let (exempt, mut findings) = match exemptions(root) {
        Ok(read) => read,
        Err(problem) => return vec![Finding::new(problem.to_string(), EXEMPTION_REMEDY)],
    };
    let consumers = graph::consumers(root);
    for (krate, by) in &consumers {
        if let [only] = by.as_slice()
            && !exempt.iter().any(|e| &e.key == krate)
        {
            findings.push(Finding::new(
                format!("  crates/{krate}: its only consumer is `{only}`, and it is not exempt"),
                REMEDY,
            ));
        }
    }
    for exemption in &exempt {
        let stale = match consumers.iter().find(|(krate, _)| krate == &exemption.key) {
            None => Some("is not a crate under crates/".to_owned()),
            Some((_, by)) if by.len() != 1 => Some(format!("has {} consumers", by.len())),
            Some(_) => None,
        };
        if let Some(stale) = stale {
            findings.push(Finding::new(
                format!(
                    "  {EXEMPTIONS_FILE}:{}: {} {stale} — delete the line",
                    exemption.line, exemption.key
                ),
                EXEMPTION_REMEDY,
            ));
        }
    }
    findings
}

/// The edit-time question: a manifest is the only way to add or remove a
/// consumer, and the exemption file is the only way to sign for one.
pub fn check_file(root: &Path, relative: &str) -> Vec<Finding> {
    let in_scope = relative == EXEMPTIONS_FILE
        || (relative.starts_with("crates/") && relative.ends_with("/Cargo.toml"));
    if in_scope { check(root) } else { Vec::new() }
}

#[cfg(test)]
#[path = "single_consumer_tests.rs"]
mod single_consumer_tests;
