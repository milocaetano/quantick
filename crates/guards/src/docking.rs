//! One docking shape: a capability is a `Call`, docked by `dock_call` and sent by hand through
//! `Hand::invoke`. `docs/architecture/docking-shape.md` shows how.
//!
//! Two checks, each over a way around that shape the tree still holds an example of. A
//! [`COUNTED`] way may not grow past its cap in the manifest's `[docking]` section; the uses left
//! are kept on purpose, for the reasons in that document. The fields of `QuantickApp` are counted
//! with them, because state kept there is a capability docked nowhere. A [`BANNED`] token may not
//! appear in its folder's production code outside the files its ban excepts.
//!
//! Comments and literal contents are masked before matching, so a doc comment naming a token is
//! never a finding.

use std::fs;
use std::path::Path;

use crate::Finding;
use crate::caps::Policy;
use crate::error::Unmeasured;
use crate::lex;
use crate::walk::{self, Links, Missed};

/// What the guard asks for when a count grew.
pub const REMEDY: &str = "A way around the docking shape grew. Dock the capability as a `Call` \
    bound `H: Lend<F>`, and have the UI invoke it by its `CommandId` instead of adding a host \
    trait or a `HostEffect` arm. A `QuantickApp` field is one too: keep the state with \
    its owner, in a crate below `ui-egui`, and reach it through a port. \
    docs/architecture/docking-shape.md shows how. An architecture move that needs one more edits \
    its number in the [docking] section of crates/guards/manifest.txt, in its own PR, with a comment saying why.";

/// What the guard asks for when the section cannot be read as data.
pub const SECTION_REMEDY: &str = "The [docking] section of crates/guards/manifest.txt could not \
    be read as data, so no count was checked. Every line is blank, a `#` comment \
    or `<token> <count>`. Fix the line the finding names.";

/// This guard's caps, one per counted way.
pub const POLICY: Policy = Policy {
    section: "docking",
    unit: "uses",
    remedy: REMEDY,
    section_remedy: SECTION_REMEDY,
};

/// A counted way: its manifest label, the folder it is counted under, and how
/// one file's masked text counts it.
type Counted = (&'static str, &'static str, fn(&[u8]) -> usize);

/// Every counted way, in report order.
const COUNTED: [Counted; 3] = [
    ("host_trait", HANDLERS, host_traits),
    ("host_effect_arm", "crates/", host_effect_arms),
    ("quantick_app_field", "crates/ui-egui/src/", app_fields),
];

const HANDLERS: &str = "crates/control-handlers/src/";

/// A token refused in the production code under one folder, the files there
/// that may hold it, and what to write instead.
struct Ban {
    token: &'static str,
    under: &'static str,
    except: &'static [&'static str],
    remedy: &'static str,
}

const REGISTER_REMEDY: &str = "Only `call.rs` registers a handler. Write the capability as a \
    `Call` and dock it from the family's `register` fn with `dock_call`, or with `dock_resolved` \
    when its input is settled against the window.";

const BANNED: [Ban; 4] = [
    Ban {
        token: ".register(",
        under: HANDLERS,
        except: &["crates/control-handlers/src/call.rs"],
        remedy: REGISTER_REMEDY,
    },
    Ban {
        token: "register_resolved",
        under: HANDLERS,
        except: &["crates/control-handlers/src/call.rs"],
        remedy: REGISTER_REMEDY,
    },
    Ban {
        token: "spec_descriptor",
        under: HANDLERS,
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
    Ban {
        token: ".control_action(",
        under: "crates/ui-egui/src/",
        except: &["crates/ui-egui/src/app/control_host/mod.rs"],
        remedy: "The hand has one entry: send the act as an `Invoke` through `Hand::invoke`, or \
            `hand_calls::run_all` when a refusal should be toasted.",
    },
];

/// Every offset where `token` stands in `text`, bounded as a word at each
/// end that is an identifier character.
fn occurrences<'a>(text: &'a [u8], token: &'a str) -> impl Iterator<Item = usize> + 'a {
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

/// `trait <Name>Host` declarations.
fn host_traits(text: &[u8]) -> usize {
    lex::words(text, "trait")
        .filter(|at| {
            let rest = &text[lex::skip_space(text, at + "trait".len())..];
            let end = rest.iter().take_while(|b| lex::is_ident(**b)).count();
            end > "Host".len() && rest[..end].ends_with(b"Host")
        })
        .count()
}

/// Match arms naming a `HostEffect` variant: the pattern before a `=>` on its line.
fn host_effect_arms(text: &[u8]) -> usize {
    occurrences(text, "HostEffect::")
        .filter(|at| {
            let mut line = text[*at..].split(|b| *b == b'\n');
            line.next()
                .is_some_and(|line| line.windows(2).any(|pair| pair == b"=>"))
        })
        .count()
}

/// The fields of `struct QuantickApp`: each lone `:` in its body outside any
/// inner bracket. A field under a `#[cfg]` counts.
fn app_fields(text: &[u8]) -> usize {
    lex::words(text, "struct")
        .map(|at| lex::skip_space(text, at + "struct".len()))
        .filter(|at| {
            let name = text[*at..].split(|b| !lex::is_ident(*b)).next();
            name == Some(b"QuantickApp".as_slice())
        })
        .filter_map(|at| {
            let open = at + text[at..].iter().position(|b| matches!(b, b'{' | b';'))?;
            Some(&text[open + 1..lex::closing(text, open)?])
        })
        .map(|body| {
            let (mut depth, mut fields) = (0usize, 0);
            for (at, byte) in body.iter().enumerate() {
                match byte {
                    b'(' | b'[' | b'{' => depth += 1,
                    b')' | b']' | b'}' => depth = depth.saturating_sub(1),
                    b':' if depth == 0
                        && body.get(at + 1) != Some(&b':')
                        && (at == 0 || body[at - 1] != b':') =>
                    {
                        fields += 1;
                    }
                    _ => {}
                }
            }
            fields
        })
        .sum()
}

/// One pass over the production tree: each counted way's total, the bans
/// broken, and every path that could not be read.
struct Scan {
    counts: Vec<(String, usize)>,
    broken: Vec<Finding>,
    missed: Vec<Missed>,
}

fn scan(root: &Path) -> Scan {
    let production = |path: &str| path.ends_with(".rs") && !lex::is_test_file(path);
    let listing = walk::files(
        root,
        "crates",
        Links::Follow,
        &walk::outside_tests,
        &production,
    );
    let mut scan = Scan {
        counts: COUNTED.map(|(label, ..)| (label.to_owned(), 0)).to_vec(),
        broken: Vec::new(),
        missed: listing.missed,
    };
    for relative in &listing.files {
        let text = match fs::read_to_string(root.join(relative)) {
            Ok(source) => lex::production(&source),
            Err(error) => {
                scan.missed.push(Missed::unread(relative, &error));
                continue;
            }
        };
        for ((_, under, count), (_, total)) in COUNTED.iter().zip(&mut scan.counts) {
            if relative.starts_with(under) {
                *total += count(&text);
            }
        }
        for ban in &BANNED {
            if !relative.starts_with(ban.under) || ban.except.contains(&relative.as_str()) {
                continue;
            }
            let uses = occurrences(&text, ban.token).count();
            if uses > 0 {
                let line = format!(
                    "  {relative}: {uses} `{}`, refused under {}",
                    ban.token, ban.under
                );
                scan.broken.push(Finding::new(line, ban.remedy));
            }
        }
    }
    scan
}

/// Each counted way's total across the production tree, or an error naming
/// every path that could not be read, never a smaller count.
pub fn inventory(root: &Path) -> Result<Vec<(String, usize)>, Unmeasured> {
    let scan = scan(root);
    if scan.missed.is_empty() {
        Ok(scan.counts)
    } else {
        Err(Unmeasured {
            missed: scan.missed.iter().map(Missed::line).collect(),
        })
    }
}

/// What could not be read, the counts over their caps, then the bans broken.
pub fn check(root: &Path) -> Vec<Finding> {
    let scan = scan(root);
    let mut findings: Vec<Finding> = scan.missed.iter().map(Missed::finding).collect();
    match POLICY.read(root) {
        Ok(caps) => findings.extend(POLICY.against(&caps, &scan.counts)),
        Err(problem) => findings.push(POLICY.unread(&problem)),
    }
    findings.extend(scan.broken);
    findings
}

#[cfg(test)]
#[path = "docking_tests.rs"]
mod docking_tests;
