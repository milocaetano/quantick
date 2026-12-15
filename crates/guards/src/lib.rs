//! Repository guards for the rules the compiler cannot see.
//!
//! [`GUARDS`] is the one registry: the binary, the tests and `--report` all
//! iterate it. Each guard enforces a `CLAUDE.md` rule that fmt, clippy, build
//! and the suite stay green without. Baselines live in `crates/guards/`; a
//! signed raise is a fragment in the baseline's `*.d/` directory.
//!
//! | Guard | `CLAUDE.md` rule it enforces | Baseline | Kind |
//! |---|---|---|---|
//! | [`size`] | a file holds at most 1,500 production lines | `size-baseline.txt` | rule; signed exceptions drain |
//! | [`extension_boundary`] | a capability docks as a new file plus one registration line | `extension-roots-baseline.txt` | migration ratchet: drains the root types' impl lines |
//! | [`ui_free`] | `ui-egui` lines that never name egui belong below it | `ui-free-baseline.txt` | migration ratchet: drains UI-free code out of `ui-egui` |
//! | [`app_lines`] | keeping the trunk small | `app-lines-baseline.txt` | migration ratchet: drains `ui-egui` production lines |
//! | [`type_size`] | keeping the trunk small | `struct-width-baseline.txt`, `impl-spread-baseline.txt` | migration ratchet: drains wide structs and spread impls |
//! | [`window_reach`] | `ui-egui` keeps painting, widgets and input | `window-reach-baseline.txt` | migration ratchet: drains window impls to the lent owner |
//! | [`direct_paint`] | `ui-egui` keeps painting, widgets and input | `direct-paint-baseline.txt` | migration ratchet: drains direct egui painting to the scene painter |
//! | [`panic_hygiene`] | owner errors are typed | `panic-hygiene-baseline.txt` | migration ratchet: drains panic sites and string errors |
//! | [`test_modules`] | tests sit in a sibling `<module>_tests.rs` | `test-modules-baseline.txt` | migration ratchet: drains inline test modules |
//! | [`context`] | instruction files only shrink | `context-baseline.txt` | rule: a ceiling per file; links resolve |
//! | [`cycle`] | no module cycles | `cycle-baseline.txt` | migration ratchet: drains module cycles |
//! | [`scratch`] | tests are deterministic | none | rule: only a scratch module asks for the temp directory |
//! | [`language`] | English is the repository's language | none | rule |
//! | [`encoding`] | sources are UTF-8, no BOM | none | rule |
//! | [`graph`] | dependency direction is one-way; leaves stay leaves | `single-consumer-exemptions.txt` | rule; stale exemptions fail |
//! | [`headless`] | everything below the shell layer is headless | `headless-allowlist.txt` | rule; stale entries fail |
//! | [`durable_write`] | the trader's files go through the durable helper | `durable-write-allowlist.txt` | rule; stale entries fail |
//! | [`generated`] | generated indexes match the code | none | rule |
//!
//! A ratchet ([`Ratchet`]) fails over its ceiling and asks for `--tighten`
//! when the measurement falls far enough below it. The crate has no
//! dependencies so `cargo test -p quantick-guards` and the edit-time hook in
//! `.claude/hooks/` stay cheap to run after every edit.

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
pub mod headless;
pub mod language;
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
/// The remedy rides on the finding, not the guard: one guard can raise
/// classes of violation whose fixes are unrelated, and a wrong remedy is
/// followed.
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
    /// Build a finding; there is no way to produce one without its remedy.
    pub fn new(line: impl Into<String>, remedy: &'static str) -> Self {
        Self {
            line: line.into(),
            remedy,
            cleanup: false,
        }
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

/// Every distinct remedy across a set of findings, once each, in the order
/// the findings raised them: the order to act in.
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
/// lower its own recorded numbers. Carried on the [`Guard`] so the binary
/// never keeps a second list.
pub struct Ratchet {
    /// The ratchet's name in output and in `--report`'s `ratchet.<name>.*` rows.
    pub name: &'static str,
    /// Lower every entry whose measurement has fallen, and the budget with
    /// them. One line per entry rewritten.
    pub tighten: fn(&Path) -> Result<Vec<String>, crate::error::GuardError>,
    /// The numbers and wordings this ratchet runs on: a borrow of the guard's
    /// own [`ratchet::Policy`], never a copy of its fields.
    pub policy: &'static ratchet::Policy,
    /// What the files this ratchet tracks measure today, summed; [`report`]
    /// shows it beside the recorded ceilings. Each guard measures its own
    /// tree, so this is not derivable from [`Ratchet::policy`].
    ///
    /// An error when the walk could not measure every path it tracks, never a
    /// smaller number: see [`ratchet::complete_total`].
    pub measured: fn(&Path) -> Result<usize, ratchet::Unmeasured>,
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
        }],
    },
    Guard {
        name: "size",
        check: size::check,
        check_file: size::check_file,
        ratchets: &[Ratchet {
            name: "size",
            tighten: size::tighten,
            policy: &size::POLICY,
            measured: size::measured,
        }],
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
        }],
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
            },
            Ratchet {
                name: "impl-spread",
                tighten: type_size::spread::tighten,
                policy: &type_size::spread::POLICY,
                measured: type_size::spread::measured,
            },
        ],
    },
    Guard {
        name: "window-reach",
        check: window_reach::check,
        check_file: window_reach::check_file,
        ratchets: &[Ratchet {
            name: "window-reach",
            tighten: window_reach::tighten,
            policy: &window_reach::POLICY,
            measured: window_reach::measured,
        }],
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
        }],
    },
    Guard {
        name: "panic-hygiene",
        check: panic_hygiene::check,
        check_file: panic_hygiene::check_file,
        ratchets: &[Ratchet {
            name: "panic-hygiene",
            tighten: panic_hygiene::tighten,
            policy: &panic_hygiene::POLICY,
            measured: panic_hygiene::measured,
        }],
    },
    Guard {
        name: "test-modules",
        check: test_modules::check,
        check_file: test_modules::check_file,
        ratchets: &[Ratchet {
            name: "test-modules",
            tighten: test_modules::tighten,
            policy: &test_modules::POLICY,
            measured: test_modules::measured,
        }],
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
        }],
    },
    Guard {
        name: "cycle",
        check: cycle::check,
        check_file: cycle::check_file,
        ratchets: &[Ratchet {
            name: "cycle",
            tighten: cycle::tighten,
            policy: &cycle::POLICY,
            measured: cycle::measured,
        }],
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
        // No ratchet: a reverse edge is never a number to negotiate with.
        name: "graph",
        check: graph::check,
        check_file: graph::check_file,
        ratchets: &[],
    },
    Guard {
        // No ratchet: every remaining site is signed in
        // `headless-allowlist.txt` with a reason.
        name: "headless",
        check: headless::check,
        check_file: headless::check_file,
        ratchets: &[],
    },
    Guard {
        // No ratchet, like `headless`: every raw write left is signed in
        // `durable-write-allowlist.txt` with a reason, and a stale entry fails.
        name: "durable-write",
        check: durable_write::check,
        check_file: durable_write::check_file,
        ratchets: &[],
    },
    Guard {
        // No ratchet: a generated file matches its code or is regenerated.
        name: "generated",
        check: generated::check,
        check_file: generated::check_file,
        ratchets: &[],
    },
];
