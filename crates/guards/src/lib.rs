//! Repository guards for the things the compiler cannot see.
//!
//! [`GUARDS`] is the list, and deliberately the only one: a file may not
//! pass 1,500 production lines ([`size`]), code that never names the UI library
//! may not pile up in the UI crate ([`ui_free`]), the instructions a session
//! loads may not either and their links resolve ([`context`]), a crate's
//! modules may not weld themselves into a cycle ([`cycle`]), everything
//! written into a tracked file is English ([`language`]), sources are UTF-8
//! without a BOM and without welded doc comments ([`encoding`]), the generated
//! indexes still say what the code says ([`generated`]), the UI crate may not
//! grow in absolute lines ([`app_lines`]), no struct may gain a field past its
//! recorded count and no type in a large crate may spread its inherent impls
//! over more files than the signed ceiling ([`type_size`]), the window may not
//! reach further into the UI crate than its signed ceiling ([`window_reach`]),
//! no file in the UI crate may paint through egui more directly than its
//! signed count ([`direct_paint`]), no production file may return a
//! `Result<_, String>` ([`panic_hygiene`]), no file may carry an inline test
//! module ([`test_modules`]), the
//! UI crate's test code may not grow in total nor any of its test files pass
//! a thousand lines unsigned ([`ui_tests`]), a
//! test's temporary directory is minted by its crate's scratch module rather
//! than spelled by hand ([`scratch`]), the crate graph runs one way and a
//! crate with one consumer is signed for ([`graph`]), everything below the
//! shell layer stays headless ([`headless`]), the trader's files are written
//! through the one durable helper ([`durable_write`]).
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
//! That cost was not paid once. A ratchet is *designed* to fire while you
//! work — that is what a ratchet is for — and each firing sent the author
//! back through a full build to read one number. A guard that expensive to
//! consult is one that gets consulted late, which is exactly when its finding
//! costs the most to act on.
//!
//! So the guards moved into a crate with no dependencies at all. `cargo test
//! --workspace` still runs them and CI is unchanged; what changed is that
//! `cargo test -p quantick-guards` is now a question you can afford to ask
//! after every edit, and the [`bin`](../quantick_guards/index.html) beside
//! this library answers it for a single file in milliseconds, which is what
//! the edit-time hook in `.claude/hooks/` calls.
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
pub mod context;
pub mod cycle;
pub mod delta;
pub mod direct_paint;
pub mod durable_write;
pub mod encoding;
pub mod error;
pub mod exemption;
pub mod extension_boundary;
pub mod fold;
pub mod generated;
pub mod graph;
pub mod guard_manifest;
pub mod headless;
pub mod language;
pub(crate) mod manifest;
pub mod panic_hygiene;
pub mod ratchet;
pub mod report;
pub mod scratch;
#[cfg(test)]
pub mod scratch_dir;
pub mod size;
#[cfg(test)]
mod strategy_describe_tests;
pub mod test_modules;
pub mod type_size;
pub mod ui_free;
pub mod ui_tests;
pub mod window_reach;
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
/// its ceiling is a capability that docked by editing the trunk, a debt total
/// over budget is a raise nobody paid for, and a baseline that does not parse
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
    /// A downward ratchet cleanup; delta checks drop it only when the base was
    /// already loose.
    pub cleanup: bool,
}

impl Finding {
    /// Build a finding. Taking the remedy at construction is the whole point:
    /// there is no way to produce a violation without saying how to fix it.
    pub fn new(line: impl Into<String>, remedy: &'static str) -> Self {
        Self {
            line: line.into(),
            remedy,
            cleanup: false,
        }
    }

    /// A ban's finding: `actual` past a fixed `cap` that no baseline can
    /// raise, or nothing at or under it. Worded once for every ban.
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

    pub(crate) fn cleanup(mut self) -> Self {
        self.cleanup = true;
        self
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

/// The half of a guard that rations a measurable quantity and can therefore
/// lower its own recorded numbers.
///
/// Carried on the [`Guard`] rather than listed a second time in the binary.
/// The first version of the cycle ratchet was registered in three places —
/// [`GUARDS`], the tighten list in `main.rs`, and the CI test file — and only
/// the third had a drift check. A ratchet added to the registry and forgotten
/// in the binary tightens nothing, silently, which is the failure shape this
/// crate exists to remove.
pub struct Ratchet {
    /// The ratchet's name in output and in `--report`'s `ratchet.<name>.*` rows.
    pub name: &'static str,
    /// Lower every entry whose measurement has fallen, and the budget with
    /// them. One line per entry rewritten.
    pub tighten: fn(&Path) -> Result<Vec<String>, crate::error::GuardError>,
    /// The numbers and wordings this ratchet runs on — the baseline it
    /// rewrites, the gap below budget it tolerates, and everything else the
    /// guard rations by.
    ///
    /// A borrow of the guard's own [`ratchet::Policy`] rather than a copy of
    /// two of its fields. The copy was here first, and it was the duplicated
    /// constant this crate files findings about: `baseline_file` and
    /// `budget_slack` were stated once in the policy and again in this
    /// registry, with nothing to fail if the two ever drifted apart — a
    /// `--tighten` success line naming a file it did not rewrite, or a
    /// nothing-to-do line quoting a slack the guard does not use.
    pub policy: &'static ratchet::Policy,
    /// What the files this ratchet tracks measure today, summed.
    ///
    /// Deliberately not derivable from [`Ratchet::policy`]: a policy owns the
    /// rationing, and each guard measures its own tree — production lines of
    /// Rust, bytes of markdown and painter calls per file have nothing in
    /// common but the number they end at. [`report`] needs that number beside
    /// the recorded ceilings to show the debt still to be written off, and
    /// asking the registry for it is what keeps a fourth ratchet from
    /// appearing in `--tighten` and nowhere else.
    ///
    /// An error when the walk could not measure every path it tracks, never a
    /// smaller number: see [`ratchet::complete_total`].
    pub measured: fn(&Path) -> Result<usize, ratchet::Unmeasured>,
    /// How a merge-base run counts this ratchet's entries; `None` for a
    /// ratchet with no delta check.
    pub delta: Option<Delta>,
}

/// How [`delta`] counts a ratchet's entries on each side of a merge base.
pub enum Delta {
    /// One entry under this label, counted by [`Ratchet::measured`].
    Scalar(&'static str),
    /// Every entry with its count.
    Each(fn(&Path) -> Result<Counts, error::GuardError>),
}

/// Each entry a ratchet tracks, with what it measures.
pub type Counts = Vec<(String, usize)>;

/// Every ratchet in [`GUARDS`], in registry order.
pub fn ratchets() -> impl Iterator<Item = &'static Ratchet> {
    GUARDS.iter().flat_map(|guard| guard.ratchets)
}

/// One guard, so the binary and the tests name the same things in the same
/// order.
pub struct Guard {
    /// How the guard is named in output.
    pub name: &'static str,
    /// Every violation across the whole repository.
    pub check: fn(&Path) -> Vec<Finding>,
    /// Every violation in one file, for the edit-time hook.
    pub check_file: fn(&Path, &str) -> Vec<Finding>,
    /// One per [`ratchet::Policy`] the guard runs on ([`type_size`] has two).
    /// Empty for the scans — [`language`] and [`encoding`] have nothing to lower.
    pub ratchets: &'static [Ratchet],
}

/// Every guard this crate runs.
pub const GUARDS: &[Guard] = &[
    Guard {
        name: "extension-boundary",
        check: extension_boundary::check,
        check_file: extension_boundary::check_file,
        ratchets: &[Ratchet {
            name: "extension-boundary",
            tighten: extension_boundary::tighten,
            policy: &extension_boundary::POLICY,
            measured: extension_boundary::measured,
            delta: Some(Delta::Each(|root| {
                Ok(extension_boundary::inventory(root)?.counts)
            })),
        }],
    },
    Guard {
        name: "size",
        check: size::check,
        check_file: size::check_file,
        // A ban: no baseline, nothing to raise or tighten.
        ratchets: &[],
    },
    Guard {
        name: "app-ui-free",
        check: ui_free::check,
        check_file: ui_free::check_file,
        ratchets: &[Ratchet {
            name: "app-ui-free",
            tighten: ui_free::tighten,
            policy: &ui_free::POLICY,
            measured: ui_free::measured,
            delta: Some(Delta::Scalar(ui_free::ENTRY)),
        }],
    },
    Guard {
        name: "app-lines",
        check: app_lines::check,
        check_file: app_lines::check_file,
        ratchets: &[Ratchet {
            name: "app-lines",
            tighten: app_lines::tighten,
            policy: &app_lines::POLICY,
            measured: app_lines::measured,
            delta: Some(Delta::Scalar(app_lines::ENTRY)),
        }],
    },
    Guard {
        name: "ui-tests",
        check: ui_tests::check,
        check_file: ui_tests::check_file,
        ratchets: &[
            Ratchet {
                name: "ui-test-lines",
                tighten: ui_tests::tighten_lines,
                policy: &ui_tests::LINES_POLICY,
                measured: ui_tests::measured,
                delta: Some(Delta::Scalar(ui_tests::ENTRY)),
            },
            Ratchet {
                name: "ui-test-files",
                tighten: ui_tests::tighten_files,
                policy: &ui_tests::FILES_POLICY,
                measured: ui_tests::measured_over_cap,
                // Only the files over the cap: one that falls under it leaves the
                // ratchet, and its dropped exception is a cut, not a shrink to explain.
                delta: Some(Delta::Each(|root| {
                    ui_tests::over_cap(root).map_err(delta::invalid)
                })),
            },
        ],
    },
    Guard {
        name: "type-size",
        check: type_size::check,
        check_file: type_size::check_file,
        ratchets: &[
            Ratchet {
                name: "struct-width",
                tighten: type_size::fields::tighten,
                policy: &type_size::fields::POLICY,
                measured: type_size::fields::measured,
                delta: Some(Delta::Each(|root| {
                    type_size::fields::counts(root).map_err(delta::invalid)
                })),
            },
            Ratchet {
                name: "impl-spread",
                tighten: type_size::spread::tighten,
                policy: &type_size::spread::POLICY,
                measured: type_size::spread::measured,
                delta: Some(Delta::Scalar(type_size::spread::LABEL)),
            },
        ],
    },
    Guard {
        name: "window-reach",
        check: window_reach::check,
        check_file: window_reach::check_file,
        ratchets: &[
            Ratchet {
                name: "window-reach",
                tighten: window_reach::tighten,
                policy: &window_reach::POLICY,
                measured: window_reach::measured,
                delta: Some(Delta::Scalar(window_reach::LABEL)),
            },
            Ratchet {
                name: "ui-handler-mentions",
                tighten: window_reach::tighten_mentions,
                policy: &window_reach::MENTIONS_POLICY,
                measured: window_reach::mentions,
                delta: None,
            },
        ],
    },
    Guard {
        name: "direct-paint",
        check: direct_paint::check,
        check_file: direct_paint::check_file,
        ratchets: &[Ratchet {
            name: "direct-paint",
            tighten: direct_paint::tighten,
            policy: &direct_paint::POLICY,
            measured: direct_paint::measured,
            delta: None,
        }],
    },
    Guard {
        name: "panic-hygiene",
        check: panic_hygiene::check,
        check_file: panic_hygiene::check_file,
        // A ban: no baseline, nothing to raise or tighten.
        ratchets: &[],
    },
    Guard {
        name: "test-modules",
        check: test_modules::check,
        check_file: test_modules::check_file,
        // A ban: no baseline, nothing to raise or tighten.
        ratchets: &[],
    },
    Guard {
        name: "context",
        check: context::check,
        check_file: context::check_file,
        ratchets: &[Ratchet {
            name: "context",
            tighten: context::tighten,
            policy: &context::POLICY,
            measured: context::measured,
            delta: None,
        }],
    },
    Guard {
        name: "cycle",
        check: cycle::check,
        check_file: cycle::check_file,
        // A ban: no baseline, nothing to raise or tighten.
        ratchets: &[],
    },
    Guard {
        name: "scratch",
        check: scratch::check,
        check_file: scratch::check_file,
        ratchets: &[],
    },
    Guard {
        name: "language",
        check: language::check,
        check_file: language::check_file,
        ratchets: &[],
    },
    Guard {
        name: "encoding",
        check: encoding::check,
        check_file: encoding::check_file,
        ratchets: &[],
    },
    Guard {
        // No ratchet: an edge either points the way the graph allows or it
        // does not, and a recorded count of reverse edges would be a number
        // to negotiate with. A single-consumer exemption is signed or it is
        // not, and a stale one is a finding, so that list only shrinks too.
        name: "graph",
        check: graph::check,
        check_file: graph::check_file,
        ratchets: &[],
    },
    Guard {
        // No ratchet, and deliberately: the tree is clean from the commit
        // that added this guard, and every remaining site is signed in
        // the manifest's [headless] section with a reason. A recorded finding count
        // would let the rule drift back one entry at a time.
        name: "headless",
        check: headless::check,
        check_file: headless::check_file,
        ratchets: &[],
    },
    Guard {
        // No ratchet, like `headless`: every raw write left is signed in
        // the manifest's [durable-write] section with a reason, and a stale entry fails.
        name: "durable-write",
        check: durable_write::check,
        check_file: durable_write::check_file,
        ratchets: &[],
    },
    Guard {
        // No ratchet: a generated file has no number to lower. It either
        // matches the code it was rendered from or it does not, and the fix is
        // always to regenerate rather than to record a new ceiling.
        name: "generated",
        check: generated::check,
        check_file: generated::check_file,
        ratchets: &[],
    },
];
