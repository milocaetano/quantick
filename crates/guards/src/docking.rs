//! One docking shape: the old ways a capability docks, counted down.
//!
//! A family docks its commands as `Call`s over a host bound `H: Lend<F>`,
//! registered by its free `register` fn and invoked by the UI through the
//! same registry an agent reaches. The older mechanisms were a hand-written
//! host trait per family (`lent_host!`), a `UiCommand` variant with its
//! `execute` arm, a hand-written handler registered outside `call.rs`, and a
//! `HostEffect` arm settling a surface's ask. No family docks through the
//! first three; the host traits and effect arms left are kept on purpose,
//! for the reasons in `docs/architecture/docking-shape.md`.
//!
//! Three parts. The ratchet keeps one recorded count per [`TOKENS`] entry in
//! the manifest's `[docking]` section, with a `!budget` over their sum:
//! growth fails, a fall asks for `--tighten`, and a raise is a signed
//! fragment like any other ratchet's. The hold keeps each [`FINISHED`] way at
//! zero in every file, and no raise lifts it.
//! The bans hold for every file, so a new one needs no row here: a
//! [`RETIRED`] token may not appear anywhere under `crates/`, tests included,
//! and a [`SCOPED`] one may not appear in its folder's production code outside
//! the files that ban excepts.
//!
//! Comments and literal contents are masked before matching, so a doc
//! comment naming a token is never a finding.

use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

use crate::Finding;
use crate::error::GuardError;
use crate::lex;
use crate::ratchet::{self, Policy, Unmeasured};
use crate::walk::{self, Links, Missed};

/// The recorded counts and their budget.
pub const BASELINE_FILE: &str = crate::guard_manifest::MANIFEST_FILE;

/// What the guard asks for when a count grew, or fell without a tighten.
pub const REMEDY: &str = "An old docking token grew. Dock the capability as a `Call` bound \
    `H: Lend<F>` on its family, registered by the family's `register` fn, and have the UI invoke \
    it by its `CommandId` instead of adding a host trait, a `UiCommand` variant, a hand-written \
    registration or a `HostEffect` arm. A count that fell needs no argument: \
    `cargo run -p quantick-guards -- --tighten` writes the new number. A deliberate raise is a \
    file at crates/guards/raises/docking--<branch>.txt, `<token> +N` and `!budget +N` with a \
    comment saying why.";

/// What the guard asks for when the budget has fallen below the counts.
pub const BUDGET_SLACK_REMEDY: &str = "The recorded counts fell and the !budget has not caught \
    up. `cargo run -p quantick-guards -- --tighten` writes the new total, only ever downward.";

/// What the guard asks for when the section cannot be read as data.
pub const BASELINE_REMEDY: &str = "The [docking] section of crates/guards/manifest.txt could not \
    be read as data, so no count was checked. Every line is blank, a `#` comment, the one \
    `!budget <count>` directive, or `<token> <count>`. Fix the line the finding names.";

/// What the guard asks for when the tree could not be scanned whole.
pub const UNMEASURED_REMEDY: &str = "A path under crates/ could not be listed or read, so the \
    docking tokens were not counted there. Fix the path the finding names. Until then the guard \
    is not reporting a clean tree; it is reporting that it could not look.";

/// What the guard asks for when a retired token is used again.
pub const RETIRED_REMEDY: &str = "This token belongs to a way of docking no file uses any more, \
    tests included. Write the capability as a `Call` bound `H: Lend<F>`, dock it from the \
    family's `register` fn with `dock_call`, and have the UI send it through `Hand::invoke`. \
    There is no exception list.";

/// What the guard asks for when a scoped ban excepts a file that is gone.
pub const EXCEPTION_REMEDY: &str = "A ban in crates/guards/src/docking.rs excepts a file that is \
    not there. Name the file that took its place, or drop the exception.";

/// What the guard asks for when a finished way of docking is used again.
pub const FINISHED_REMEDY: &str = "This way of docking is finished: no file may use it, and no \
    raise allows one. Write the capability as a `Call` bound \
    `H: Lend<F>`, dock it with `dock_call`, and have the UI invoke it by its `CommandId`.";

/// This guard's ratchet: the shared mechanism, with this guard's wording.
pub const POLICY: Policy = Policy {
    baseline_file: BASELINE_FILE,
    section: "docking",
    // Zero: every counted token needs an entry, so a new one fails.
    threshold: 0,
    // Zero: a count is a handful of sites, and each removed site is a
    // concept gone; the ceiling follows it down at once.
    slack: 0,
    budget_slack: 0,
    // Zero: the budget sums signed permissions.
    budget_headroom: 0,
    unit: "old docking tokens",
    remedy: REMEDY,
    budget_remedy: REMEDY,
    budget_slack_remedy: BUDGET_SLACK_REMEDY,
    baseline_remedy: BASELINE_REMEDY,
};

/// One counted way of docking: its manifest label, the production tree it
/// is counted over, a file inside that tree it is not counted in, and how
/// one file's masked text counts it.
pub struct Token {
    pub label: &'static str,
    pub under: &'static str,
    pub except: Option<&'static str>,
    pub count: fn(&[u8]) -> usize,
}

/// Every counted token, in manifest order.
pub const TOKENS: [Token; 5] = [
    Token {
        label: "lent_host",
        under: "crates/",
        except: None,
        count: lent_host_uses,
    },
    Token {
        label: "host_trait",
        under: "crates/control-handlers/src/",
        except: None,
        count: host_traits,
    },
    Token {
        label: "ui_command_variant",
        under: "crates/",
        except: None,
        count: ui_command_variants,
    },
    Token {
        label: "handler_registration",
        under: "crates/control-handlers/src/",
        // The one erasure every typed call docks through.
        except: Some("crates/control-handlers/src/call.rs"),
        count: registrations,
    },
    Token {
        label: "host_effect_arm",
        under: "crates/",
        except: None,
        count: host_effect_arms,
    },
];

/// A line that matches a counted token but is already the target shape.
pub struct TargetShape {
    pub label: &'static str,
    pub file: &'static str,
    pub code: &'static str,
}

/// The lines not counted, each for the reason in `docs/architecture/docking-shape.md`.
/// Each entry excuses one match of its exact code in its one file: a second
/// copy, a changed line or the same line in another file is counted.
pub const TARGET_SHAPE: [TargetShape; 2] = [
    // Queues the trader's call for `Hand::invoke`: the guide's step 4.
    TargetShape {
        label: "host_effect_arm",
        file: "crates/ui-model/src/late_effects.rs",
        code: "HostEffect::Hand(call) => self.hand.push(call),",
    },
    // Names the bounds the whole registry needs, with no method of its own.
    TargetShape {
        label: "host_trait",
        file: "crates/control-handlers/src/standard.rs",
        code: "trait StandardHost: $($bounds)+ {}",
    },
];

/// The counted ways no family may use again, by their token's label.
pub const FINISHED: [&str; 3] = ["lent_host", "ui_command_variant", "handler_registration"];

/// The tokens no Rust file under `crates/` may hold, tests included.
pub const RETIRED: &[&str] = &[
    "AnnotateHost",
    "AppearanceHost",
    "AttentionHost",
    "BookCall",
    "CanvasHost",
    "ChartStyleHost",
    "DeskHost",
    "DrawingDefaultsHost",
    "HandIndicator",
    "HomeTabHost",
    "IndicatorControlHost",
    "LayoutHost",
    "MarketPaletteHost",
    "OrderflowSettingsHost",
    "PaperHost",
    "RailMagnetHost",
    "ReplayHost",
    "StrategyDescribeHost",
    "SwitchHost",
    "UiCommand::ApplyLayoutPreset",
    "UiCommand::Canvas",
    "UiCommand::DescribeStrategy",
    "UiCommand::Desk",
    "UiCommand::History",
    "UiCommand::MoveContextChart",
    "UiCommand::OpenAlerts",
    "UiCommand::OpenOrderFlowPanel",
    "UiCommand::Settings",
    "UiCommand::ShowMarketPalette",
    "UiCommand::ShowToast",
    "UiCommand::StrategyDesk",
    "UiCommand::Window",
    "UiCommand::Workspace",
    "UiCommandHost",
    "UiCommandPort",
    "WidgetHost",
    "WindowAct::CloseWidget",
    "WindowAct::SetRailMagnet",
    "WindowHost",
    "WorkspaceBookHost",
    "WorkspaceHand",
    "action!",
    "agent_action",
    "guide_input",
    "hand_calls::deal_recording",
    "hand_calls::run",
    "hand_calls::toolbar",
    "journal_answer",
    "lent_host!",
    "mutation!",
    "register_typed",
    "register_typed_outside_replay",
    "run_addressed_pane",
    "run_typed",
    "settle_market_palette",
    "style_owner",
    "switch_layout_index",
    "through_workspaces",
    "ui_command_host!",
];

/// A token refused in the production code under one folder, the files there
/// that may hold it, and what to write instead.
pub struct Scoped {
    pub token: &'static str,
    pub under: &'static str,
    pub except: &'static [&'static str],
    pub remedy: &'static str,
}

/// Every ban that holds in one folder only.
pub const SCOPED: &[Scoped] = &[
    // Refused by name, so an import is a finding too; a call to it is also a
    // finished `handler_registration`.
    Scoped {
        token: "register_resolved",
        under: "crates/control-handlers/src/",
        except: &["crates/control-handlers/src/call.rs"],
        remedy: "Only `call.rs` registers a handler. Write the capability as a `Call` and dock it \
            from the family's `register` fn with `dock_call`, or with `dock_resolved` when \
            its input is settled against the window.",
    },
    Scoped {
        token: "spec_descriptor",
        under: "crates/control-handlers/src/",
        except: &[
            "crates/control-handlers/src/call.rs",
            // The observer's reads are bound to their schemas by hand.
            "crates/control-handlers/src/observer/reads.rs",
            // The pane menu publishes one descriptor for each of its versions.
            "crates/control-handlers/src/pane_menu.rs",
        ],
        remedy: "`dock_call` builds a call's descriptor from its `CallSpec`. Put what the spec \
            cannot say (a version, a schema, a posture) in the call's `PUBLISH`.",
    },
    // Window code that sends an act by hand never reaches past `Hand::invoke`.
    Scoped {
        token: ".control_action(",
        under: "crates/ui-egui/src/",
        except: &["crates/ui-egui/src/app/control_host/mod.rs"],
        remedy: "The hand has one entry: send the act as an `Invoke` through `Hand::invoke`, or \
            `hand_calls::run_all` when a refusal should be toasted.",
    },
];

/// Every offset where `token` stands in `text`, bounded as a word at each
/// end that is an identifier character.
pub fn occurrences<'a>(text: &'a [u8], token: &'a str) -> impl Iterator<Item = usize> + 'a {
    let needle = token.as_bytes();
    let (first, last) = (needle[0], needle[needle.len() - 1]);
    (0..text.len().saturating_sub(needle.len() - 1)).filter(move |&at| {
        text[at..].starts_with(needle)
            && (!lex::is_ident(first) || at == 0 || !lex::is_ident(text[at - 1]))
            && (!lex::is_ident(last)
                || text
                    .get(at + needle.len())
                    .is_none_or(|b| !lex::is_ident(*b)))
    })
}

/// The identifier starting at `at`.
fn ident(text: &[u8], at: usize) -> &[u8] {
    let end = at + text[at..].iter().take_while(|b| lex::is_ident(**b)).count();
    &text[at..end]
}

/// `lent_host! { .. }` invocations; the macro's own recursion is `(@from ..)`.
fn lent_host_uses(text: &[u8]) -> usize {
    occurrences(text, "lent_host!")
        .filter(|at| text.get(lex::skip_space(text, at + "lent_host!".len())) == Some(&b'{'))
        .count()
}

/// `trait <Name>Host` declarations.
fn host_traits(text: &[u8]) -> usize {
    lex::words(text, "trait")
        .filter(|at| {
            let name = ident(text, lex::skip_space(text, at + "trait".len()));
            name.len() > "Host".len() && name.ends_with(b"Host")
        })
        .count()
}

/// The variants of `enum UiCommand`.
fn ui_command_variants(text: &[u8]) -> usize {
    lex::words(text, "enum")
        .filter_map(|at| {
            let name_at = lex::skip_space(text, at + "enum".len());
            (ident(text, name_at) == b"UiCommand").then_some(name_at)
        })
        .filter_map(|name_at| {
            let open = name_at + text[name_at..].iter().position(|b| *b == b'{')?;
            Some(variants(&text[open + 1..lex::closing(text, open)?]))
        })
        .sum()
}

/// The variants in an enum body: an identifier opening the body or following
/// a comma at its top level, after any attributes.
fn variants(body: &[u8]) -> usize {
    let mut count = 0;
    let mut depth = 0usize;
    let mut expecting = true;
    let mut at = 0;
    while at < body.len() {
        let byte = body[at];
        if depth == 0 && expecting && !byte.is_ascii_whitespace() {
            if byte == b'#' {
                at += body[at..]
                    .iter()
                    .position(|b| *b == b']')
                    .unwrap_or(body.len() - at);
            } else {
                count += usize::from(lex::is_ident(byte));
                expecting = false;
            }
        }
        match byte {
            b'(' | b'{' | b'[' => depth += 1,
            b')' | b'}' | b']' => depth = depth.saturating_sub(1),
            b',' if depth == 0 => expecting = true,
            _ => {}
        }
        at += 1;
    }
    count
}

/// Hand-written handler registrations: the untyped door and the typed
/// helpers, each counted where it is called rather than imported.
fn registrations(text: &[u8]) -> usize {
    let called = |token: &'static str| {
        occurrences(text, token)
            .filter(|at| {
                let next = lex::skip_space(text, at + token.len());
                matches!(text.get(next), Some(b'(' | b':'))
            })
            .count()
    };
    occurrences(text, ".register(").count()
        + [
            "register_typed",
            "register_typed_outside_replay",
            "register_resolved",
        ]
        .into_iter()
        .map(called)
        .sum::<usize>()
}

/// Match arms naming a `HostEffect` variant: the pattern before a `=>` on its line.
fn host_effect_arms(text: &[u8]) -> usize {
    occurrences(text, "HostEffect::")
        .filter(|at| {
            let rest = &text[*at..];
            let line = &rest[..rest.iter().position(|b| *b == b'\n').unwrap_or(rest.len())];
            line.windows(2).any(|pair| pair == b"=>")
        })
        .count()
}

/// How many of `token`'s matches in one file are [`TARGET_SHAPE`] lines.
fn excused(token: &Token, relative: &str, text: &[u8]) -> usize {
    TARGET_SHAPE
        .iter()
        .filter(|shape| shape.label == token.label && shape.file == relative)
        .filter(|shape| occurrences(text, shape.code).next().is_some())
        .count()
}

/// Each token's count across the production tree today, in [`TOKENS`]
/// order; an error naming every path that could not be read, never a
/// smaller count.
pub fn inventory(root: &Path) -> Result<Vec<(String, usize)>, Unmeasured> {
    let production = |path: &str| path.ends_with(".rs") && !lex::is_test_file(path);
    let listing = walk::files(
        root,
        "crates",
        Links::Follow,
        &walk::outside_tests,
        &production,
    );
    let mut missed: Vec<String> = listing.missed.iter().map(Missed::line).collect();
    let mut counts: BTreeMap<&str, usize> = TOKENS.iter().map(|t| (t.label, 0)).collect();
    for relative in &listing.files {
        let applies: Vec<&Token> = TOKENS
            .iter()
            .filter(|t| relative.starts_with(t.under) && t.except != Some(relative.as_str()))
            .collect();
        if applies.is_empty() {
            continue;
        }
        let source = match fs::read_to_string(root.join(relative)) {
            Ok(source) => source,
            Err(error) => {
                missed.push(format!("  {relative}: unreadable: {error}"));
                continue;
            }
        };
        let text = lex::production(&source);
        for token in applies {
            let old = (token.count)(&text) - excused(token, relative, &text);
            *counts.get_mut(token.label).unwrap() += old;
        }
    }
    let counts: Vec<(String, usize)> = TOKENS
        .iter()
        .map(|t| (t.label.to_owned(), counts[t.label]))
        .collect();
    ratchet::complete_total(&counts, &missed).map(|_| counts)
}

/// The rationed total today. An error when the walk could not read every
/// path, never a smaller number.
pub fn measured(root: &Path) -> Result<usize, Unmeasured> {
    inventory(root).map(|counts| ratchet::total(&counts))
}

/// The finished ways one file's production code uses past what it may hold.
fn held_in(relative: &str, source: &str) -> Vec<Finding> {
    if lex::is_test_file(relative) {
        return Vec::new();
    }
    let text = lex::production(source);
    let over = |way: &&str| {
        let token = TOKENS.iter().find(|token| token.label == *way)?;
        if !relative.starts_with(token.under) || token.except == Some(relative) {
            return None;
        }
        let count = (token.count)(&text);
        let line = format!("  {relative}: {count} {way}, a finished way of docking");
        (count > 0).then(|| Finding::new(line, FINISHED_REMEDY))
    };
    FINISHED.iter().filter_map(over).collect()
}

/// The scoped bans one file's production code breaks.
fn scoped_in(relative: &str, source: &str) -> Vec<Finding> {
    if lex::is_test_file(relative) {
        return Vec::new();
    }
    let text = lex::production(source);
    let broken = |ban: &Scoped| {
        if !relative.starts_with(ban.under) || ban.except.contains(&relative) {
            return None;
        }
        let count = occurrences(&text, ban.token).count();
        let line = format!(
            "  {relative}: {count} `{}`, refused under {}",
            ban.token, ban.under
        );
        (count > 0).then(|| Finding::new(line, ban.remedy))
    };
    SCOPED.iter().filter_map(broken).collect()
}

/// The retired tokens one file holds, in its tests or out of them.
fn retired_in(relative: &str, source: &str) -> Vec<Finding> {
    let chars: Vec<char> = source.chars().collect();
    let text: String = lex::mask(&chars).into_iter().collect();
    let held = |token: &&str| {
        let count = occurrences(text.as_bytes(), token).count();
        let line = format!("  {relative}: {count} `{token}`, a retired way of docking");
        (count > 0).then(|| Finding::new(line, RETIRED_REMEDY))
    };
    RETIRED.iter().filter_map(held).collect()
}

/// Every ban one file breaks.
fn banned_in(root: &Path, relative: &str) -> Vec<Finding> {
    let Ok(source) = fs::read_to_string(root.join(relative)) else {
        let line = format!("  {relative}: unreadable");
        return vec![Finding::new(line, UNMEASURED_REMEDY)];
    };
    let mut findings = held_in(relative, &source);
    findings.extend(scoped_in(relative, &source));
    findings.extend(retired_in(relative, &source));
    findings
}

/// The excepted files that are gone: an exception does not outlive its file.
fn stale_exceptions(root: &Path) -> Vec<Finding> {
    SCOPED
        .iter()
        .flat_map(|ban| ban.except.iter().map(move |file| (ban.token, file)))
        .filter(|(_, file)| !root.join(file).is_file())
        .map(|(token, file)| {
            let line = format!("  {file}: gone, and still excepted from the `{token}` ban");
            Finding::new(line, EXCEPTION_REMEDY)
        })
        .collect()
}

/// Every ban over the whole tree, tests included.
pub fn banned(root: &Path) -> Vec<Finding> {
    let mut findings = stale_exceptions(root);
    let rust = |path: &str| path.ends_with(".rs");
    let listing = walk::files(root, "crates", Links::Follow, &walk::outside_target, &rust);
    findings.extend(
        (listing.missed.iter()).map(|missed| Finding::new(missed.line(), UNMEASURED_REMEDY)),
    );
    for relative in listing.files {
        findings.extend(banned_in(root, &relative));
    }
    findings
}

/// The counts against their recorded ceilings and budget.
fn rationed(root: &Path) -> Vec<Finding> {
    match POLICY.baseline(root) {
        Err(problem) => vec![POLICY.unparsed(&problem)],
        Ok(recorded) => match inventory(root) {
            Ok(counts) => POLICY.against(&recorded, &counts, 0, &|label| {
                TOKENS.iter().any(|token| token.label == label)
            }),
            Err(unmeasured) => vec![Finding::new(format!("  {unmeasured}"), UNMEASURED_REMEDY)],
        },
    }
}

/// The counts against their recorded ceilings and budget, then every ban.
pub fn check(root: &Path) -> Vec<Finding> {
    let mut findings = rationed(root);
    findings.extend(banned(root));
    findings
}

/// The edit-time question: a Rust file under `crates/` asks for the counts,
/// which are sums over the tree, and for the bans in that file; this
/// ratchet's data asks for the counts.
pub fn check_file(root: &Path, relative: &str) -> Vec<Finding> {
    let source = relative.starts_with("crates/") && relative.ends_with(".rs");
    let mut findings = if source || POLICY.owns(relative) {
        rationed(root)
    } else {
        Vec::new()
    };
    if source {
        findings.extend(banned_in(root, relative));
    }
    findings
}

/// Lower each count that fell, and the budget with them. Refused when the
/// tree could not be scanned whole.
pub fn tighten(root: &Path) -> Result<Vec<String>, GuardError> {
    let counts =
        inventory(root).map_err(|unmeasured| GuardError::unmeasured(POLICY.section, unmeasured))?;
    POLICY.tighten(root, &counts, 0)
}

#[cfg(test)]
#[path = "docking_tests.rs"]
mod docking_tests;
