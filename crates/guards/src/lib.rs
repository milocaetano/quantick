//! Repository guards for the things the compiler cannot see: each rule here can break while fmt,
//! clippy, build and the whole suite stay green.
//!
//! [`GUARDS`] is the registry, and the only list the binary and the tests read. *Rule* means a
//! violation is a finding and there is no number to negotiate; a rule's section holds its signed
//! exceptions, or the declared shapes for [`extension_boundary`]. *Cap* is a recorded number with
//! room above the tree, never raised, except a docking count, which an architecture move may edit.
//! Every section is in `crates/guards/manifest.txt`.
//!
//! | Guard | What it enforces | Baseline | Kind |
//! | --- | --- | --- | --- |
//! | [`extension_boundary`] | the declared shapes of the window's roots and ports, and the lines of the two root types | `[extension-boundary]` | rule for shapes, cap for lines |
//! | [`docking`] | the old ways a capability docks do not grow, and the finished ones stay gone | `[docking]` | cap over the uses kept on purpose; rule for the finished ways and the per-folder bans |
//! | [`size`] | no production file passes 1,500 lines | none | rule |
//! | [`app_lines`] | the production lines of `ui-egui` | `[app-lines]` | cap |
//! | [`ui_test_lines`] | the test lines of `ui-egui` | `[ui-test-lines]` | cap |
//! | [`panic_hygiene`] | no `Result<_, String>` and no inline test module in production code | none | rule |
//! | [`cycle`] | no module cycle inside a crate | none | rule |
//! | [`scratch`] | only a scratch module asks for the temporary directory | none | rule |
//! | [`language`] | everything written into a tracked file is English | none | rule |
//! | [`encoding`] | sources are UTF-8 with no BOM, no mojibake and no welded doc comments | none | rule |
//! | [`graph`] | the crate graph runs one way, manifests inherit versions and lints, a crate with one consumer is signed for | `[single-consumer]` | rule |
//! | [`headless`] | no UI toolkit, async, thread, wall clock or hash map below the shell layer (network is not scanned), no toolkit in `shell-runtime`, no clock or thread in `ui-egui` | `[headless]` | rule |
//! | [`durable_write`] | the trader's files are written through the one durable helper | `[durable-write]` | rule |
//! | [`generated`] | the hook document matches the hooks the code reads, and Markdown links resolve | none | rule |
//!
//! The crate has no dependencies, so `cargo test -p quantick-guards` builds nothing else.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "a dev-only crate: a failed check or fixture panics like `assert!`"
)]

pub mod app_lines;
pub mod caps;
pub mod cycle;
pub mod docking;
pub mod durable_write;
pub mod encoding;
pub mod error;
pub mod exemption;
pub mod extension_boundary;
pub mod generated;
pub mod graph;
pub mod guard_manifest;
pub mod headless;
pub mod language;
pub(crate) mod lex;
pub(crate) mod manifest;
pub mod panic_hygiene;
pub mod report;
pub mod scratch;
#[cfg(test)]
pub mod scratch_dir;
pub mod size;
#[cfg(test)]
mod strategy_describe_tests;
pub mod ui_test_lines;
pub(crate) mod walk;
#[cfg(test)]
mod wire_reach_tests;

use std::path::{Path, PathBuf};

/// The workspace root, from this crate's manifest directory.
pub fn workspace_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .expect("crates/guards sits two levels below the workspace root")
        .to_path_buf()
}

/// One violation, carrying the instruction that fixes *it*.
///
/// The remedy rides on the finding, attached where the finding is built, because one guard can have
/// several classes of violation whose fixes are unrelated, and a wrong remedy is followed. It is
/// never derived from the finding's wording.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Finding {
    /// The violation, already formatted for output.
    pub line: String,
    /// What to do about this one.
    pub remedy: &'static str,
}

impl Finding {
    /// Build a finding. The remedy is a constructor argument, so no violation can be produced
    /// without saying how to fix it.
    pub fn new(line: impl Into<String>, remedy: &'static str) -> Self {
        Self {
            line: line.into(),
            remedy,
        }
    }

    /// A ban's finding: `actual` past a fixed `cap` that no manifest
    /// line can raise, or nothing at or under it. Worded once for every ban.
    pub fn over_cap(
        path: &str,
        actual: usize,
        cap: usize,
        unit: &str,
        remedy: &'static str,
    ) -> Option<Self> {
        (actual > cap).then(|| {
            Self::new(
                format!(
                    "  {path}: {actual} {unit}, over the {cap} cap (+{})",
                    actual - cap
                ),
                remedy,
            )
        })
    }
}

/// Every finding's line, joined: what the guards' unit tests assert against.
#[cfg(test)]
pub(crate) fn lines(findings: &[Finding]) -> String {
    let lines: Vec<&str> = findings.iter().map(|f| f.line.as_str()).collect();
    lines.join("\n")
}

/// Every distinct remedy across a set of findings, once each, in the order the findings raised
/// them, which is the order to act in.
pub fn remedies(findings: &[Finding]) -> Vec<&'static str> {
    let mut out: Vec<&'static str> = Vec::new();
    for finding in findings {
        if !out.contains(&finding.remedy) {
            out.push(finding.remedy);
        }
    }
    out
}

/// One guard, so the binary and the tests name the same things in the same
/// order.
pub struct Guard {
    /// How the guard is named in output.
    pub name: &'static str,
    /// Every violation across the whole repository.
    pub check: fn(&Path) -> Vec<Finding>,
}

/// Every guard this crate runs.
pub const GUARDS: &[Guard] = &[
    Guard {
        name: "extension-boundary",
        check: extension_boundary::check,
    },
    Guard {
        name: "docking",
        check: docking::check,
    },
    Guard {
        name: "size",
        check: size::check,
    },
    Guard {
        name: "app-lines",
        check: app_lines::check,
    },
    Guard {
        name: "ui-tests",
        check: ui_test_lines::check,
    },
    Guard {
        name: "panic-hygiene",
        check: panic_hygiene::check,
    },
    Guard {
        name: "cycle",
        check: cycle::check,
    },
    Guard {
        name: "scratch",
        check: scratch::check,
    },
    Guard {
        name: "language",
        check: language::check,
    },
    Guard {
        name: "encoding",
        check: encoding::check,
    },
    Guard {
        name: "graph",
        check: graph::check,
    },
    Guard {
        name: "headless",
        check: headless::check,
    },
    Guard {
        name: "durable-write",
        check: durable_write::check,
    },
    Guard {
        name: "generated",
        check: generated::check,
    },
];
