//! Repository guards for the things the compiler cannot see.
//!
//! [`GUARDS`] is the list, and deliberately the only one: a file may not
//! pass 1,500 production lines ([`size`]), a crate's
//! modules may not weld themselves into a cycle ([`cycle`]), everything
//! written into a tracked file is English ([`language`]), sources are UTF-8
//! without a BOM and without welded doc comments ([`encoding`]), the generated
//! indexes still say what the code says and Markdown links resolve
//! ([`generated`]), the UI crate stays under its cap, UI-free or
//! not ([`app_lines`]), the window's and ports' declared shapes hold
//! ([`extension_boundary`]), no production file may return a
//! `Result<_, String>` nor carry an inline test module ([`panic_hygiene`]), the
//! UI crate's test code stays under its cap ([`ui_test_lines`]), a
//! test's temporary directory is minted by its crate's scratch module rather
//! than spelled by hand ([`scratch`]), the crate graph runs one way and a
//! crate with one consumer is signed for ([`graph`]), everything below the
//! shell layer stays headless ([`headless`]), the trader's files are written
//! through the one durable helper ([`durable_write`]), and the old ways a
//! capability docks do not grow while the finished ones stay gone
//! ([`docking`]).
//!
//! Each is a rule `CLAUDE.md` states and each fails invisibly — fmt, clippy,
//! build and the whole suite stay green while it is broken. Counting them
//! here was how this paragraph fell a rule behind twice; the registry
//! counts.
//!
//! # Why this is a crate rather than three test files
//!
//! It used to be three test files under `crates/ui-egui/tests/`. None of them
//! imported anything from `quantick-ui-egui` — they read files and count lines,
//! and `std` is the whole dependency — but an integration test living in a
//! crate's `tests/` directory makes cargo build that crate first. So asking
//! the cheapest question in the repo meant building the largest crate in it:
//! four minutes of link for five seconds of work, on a warm `target/`.
//!
//! That cost was not paid once: each firing sent the author
//! back through a full build to read one number. A guard that expensive to
//! consult is one that gets consulted late, which is exactly when its finding
//! costs the most to act on.
//!
//! So the guards moved into a crate with no dependencies at all. `cargo test
//! --workspace` still runs them and CI is unchanged; what changed is that
//! `cargo test -p quantick-guards` is now a question you can afford to ask
//! after every edit, and the [`bin`](../quantick_guards/index.html) beside
//! this library prints the same findings with their fixes.
//!
//! The rules did not soften. Every threshold, every keyword and every
//! grandfathered path came across unchanged; the only guard whose reach grew
//! is [`encoding`], which now sees every crate rather than only the one it
//! was born inside.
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
/// The remedy rides on the finding rather than on the guard, because the size
/// guard has three classes of violation whose fixes are unrelated: a file over
/// its ceiling is a capability that docked by editing the trunk, a count over
/// its cap is code in the wrong crate, and a manifest line that does not parse
/// is a typo in a data file. A wrong remedy is worse than a terse one — it is
/// followed.
///
/// The first attempt made the remedy a function of the finding *strings*,
/// which meant classifying a violation by sniffing its own prose for
/// substrings. That is the duplicated-constant defect this repository files
/// against code: reword a message and the classifier silently starts handing
/// out the wrong instruction, with nothing to fail. Attaching the remedy where
/// the finding is *built* makes the two impossible to separate.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Finding {
    /// The violation, already formatted for output.
    pub line: String,
    /// What to do about this one.
    pub remedy: &'static str,
}

impl Finding {
    /// Build a finding. Taking the remedy at construction is the whole point:
    /// there is no way to produce a violation without saying how to fix it.
    pub fn new(line: impl Into<String>, remedy: &'static str) -> Self {
        Self {
            line: line.into(),
            remedy,
        }
    }

    /// A ban's finding: `actual` past a fixed `cap` that no manifest line
    /// can raise, or nothing at or under it. Worded once for every ban.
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

/// Every distinct remedy across a set of findings, in the order the findings
/// raised them, each appearing once.
///
/// Order is the order to act in, and it comes from the findings rather than
/// from a fixed list, so a guard that grows a fourth class needs no edit here.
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
        // No recorded count: an edge either points the way the graph allows or it
        // does not, and a recorded count of reverse edges would be a number
        // to negotiate with. A single-consumer exemption is signed or it is
        // not, and a stale one is a finding, so that list only shrinks too.
        name: "graph",
        check: graph::check,
    },
    Guard {
        // No recorded count, and deliberately: the tree is clean from the commit
        // that added this guard, and every remaining site is signed in
        // the manifest's [headless] section with a reason. A recorded finding count
        // would let the rule drift back one entry at a time.
        name: "headless",
        check: headless::check,
    },
    Guard {
        // Like `headless`: every raw write left is signed in
        // the manifest's [durable-write] section with a reason, and a stale entry fails.
        name: "durable-write",
        check: durable_write::check,
    },
    Guard {
        // A generated file matches the code it was rendered from or it does
        // not, and the fix is always to regenerate it.
        name: "generated",
        check: generated::check,
    },
];
