//! One docking shape: the old ways a capability docks, counted down.
//!
//! A family docks its commands as `Call`s over a host bound `H: Lend<F>`,
//! registered by its free `register` fn and invoked by the UI through the
//! same registry an agent reaches. The older mechanisms were a hand-written
//! host trait per family (`lent_host!`), a `UiCommand` variant with its
//! `execute` arm, a hand-written handler registered outside `call.rs`, and a
//! `HostEffect` arm settling a surface's ask. Trade alone still docks through
//! the first two; the host traits and effect arms left are kept on purpose,
//! for the reasons in `docs/architecture/docking-shape.md`.
//!
//! Three parts. The ratchet keeps one recorded count per [`TOKENS`] entry in
//! the manifest's `[docking]` section, with a `!budget` over their sum:
//! growth fails, a fall asks for `--tighten`, and a raise is a signed
//! fragment like any other ratchet's. The hold keeps each [`FINISHED`] way at
//! zero outside the one file that may still use it, and no raise lifts it.
//! The ban holds every [`CONVERTED`] family at zero: its files may not hold
//! the tokens it was converted away from, and its retired tokens may not
//! appear anywhere under `crates/`, tests included. A converted family is one
//! row; it never comes back off.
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

/// What the guard asks for when a converted family holds an old token.
pub const CONVERTED_REMEDY: &str = "A family converted to the one docking shape holds a token it \
    was converted away from. Write the capability as a `Call` bound `H: Lend<F>`, dock it from \
    the family's `register` fn with `dock_call`, and have the UI invoke it by its `CommandId`. \
    There is no exception list: a converted family stays converted.";

/// What the guard asks for when a finished way of docking is used again.
pub const FINISHED_REMEDY: &str = "This way of docking is finished: only the trade family's own \
    file may still use it, and no raise allows another. Write the capability as a `Call` bound \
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

/// A counted way no family but trade may use again: its token's label, and
/// the one file that may still hold it with how many it may hold there.
pub struct Finished {
    pub label: &'static str,
    pub except: Option<(&'static str, usize)>,
}

/// Every finished way.
pub const FINISHED: [Finished; 3] = [
    Finished {
        label: "lent_host",
        except: Some(("crates/control-handlers/src/trade.rs", 1)),
    },
    Finished {
        label: "ui_command_variant",
        except: Some(("crates/ui-model/src/command.rs", 1)),
    },
    Finished {
        label: "handler_registration",
        except: None,
    },
];

/// A family converted to the one shape: its files and the tokens they may
/// no longer hold, and the tokens it retired from every file under `crates/`.
pub struct Converted {
    pub family: &'static str,
    pub files: &'static [&'static str],
    pub refused: &'static [&'static str],
    pub retired: &'static [&'static str],
}

/// Every converted family.
pub const CONVERTED: &[Converted] = &[
    Converted {
        family: "alerts",
        files: &["crates/control-handlers/src/alerts.rs"],
        refused: &[
            "lent_host!",
            "register_outside_replay",
            "register_typed",
            "register_typed_outside_replay",
            "action!",
            "mutation!",
        ],
        retired: &["UiCommand::OpenAlerts"],
    },
    Converted {
        family: "workspace_book",
        files: &[
            "crates/control-handlers/src/workspace_book.rs",
            "crates/control-handlers/src/workspace_book/calls.rs",
            "crates/control-handlers/src/workspace_book/colour_popover.rs",
            "crates/control-handlers/src/workspace_book/manage.rs",
            "crates/control-handlers/src/workspace_book/revert.rs",
            "crates/control-handlers/src/workspace_book/switch.rs",
        ],
        refused: &[
            "lent_host!",
            "register_outside_replay",
            "register_typed",
            "register_typed_outside_replay",
            "action!",
            "mutation!",
        ],
        retired: &[
            "UiCommand::Workspace",
            "WorkspaceBookHost",
            "WorkspaceHand",
            "BookCall",
            "through_workspaces",
        ],
    },
    Converted {
        family: "layout",
        files: &[
            "crates/control-handlers/src/layout.rs",
            "crates/control-handlers/src/layout/stack.rs",
            "crates/control-handlers/src/layout/v2.rs",
        ],
        refused: &[
            "lent_host!",
            "register_outside_replay",
            "register_typed",
            "register_typed_outside_replay",
            "action!",
            "mutation!",
        ],
        retired: &[
            "UiCommand::ApplyLayoutPreset",
            "UiCommand::MoveContextChart",
            "LayoutHost",
            "switch_layout_index",
        ],
    },
    Converted {
        family: "notify",
        files: &["crates/control-handlers/src/notify.rs"],
        refused: &["lent_host!", ".register(", "register_outside_replay"],
        retired: &["AttentionHost", "UiCommand::ShowToast"],
    },
    Converted {
        family: "widgets",
        files: &["crates/control-handlers/src/widgets.rs"],
        refused: &["lent_host!", ".register(", "register_outside_replay"],
        retired: &["WidgetHost", "WindowAct::CloseWidget"],
    },
    Converted {
        family: "drawing_magnet",
        files: &["crates/control-handlers/src/drawing_magnet.rs"],
        refused: &["lent_host!", ".register(", "register_outside_replay"],
        retired: &["RailMagnetHost", "WindowAct::SetRailMagnet"],
    },
    Converted {
        family: "indicator_host",
        files: &[
            "crates/control-handlers/src/chart_context.rs",
            "crates/control-handlers/src/indicator_guide.rs",
            "crates/control-handlers/src/indicator_host.rs",
            "crates/control-handlers/src/indicator_picker.rs",
            "crates/control-handlers/src/native_indicator.rs",
            "crates/control-handlers/src/script.rs",
            "crates/control-handlers/src/script_editor.rs",
        ],
        refused: &[
            "lent_host!",
            ".register(",
            "register_outside_replay",
            "register_typed",
            "register_typed_outside_replay",
            "journal_answer",
            "spec_descriptor",
        ],
        retired: &["IndicatorControlHost", "guide_input"],
    },
    Converted {
        family: "desk",
        files: &[
            "crates/control-handlers/src/desk.rs",
            "crates/control-handlers/src/deal_recording.rs",
        ],
        refused: &["lent_host!", ".register(", "register_outside_replay"],
        retired: &["DeskHost", "UiCommand::Desk", "UiCommand::Settings"],
    },
    Converted {
        family: "orderflow_settings",
        files: &["crates/control-handlers/src/orderflow_settings.rs"],
        refused: &["lent_host!", ".register(", "register_outside_replay"],
        retired: &["OrderflowSettingsHost", "UiCommand::OpenOrderFlowPanel"],
    },
    Converted {
        family: "appearance",
        files: &["crates/control-handlers/src/appearance.rs"],
        refused: &["lent_host!", ".register(", "register_typed_outside_replay"],
        retired: &["AppearanceHost"],
    },
    Converted {
        family: "window_surface",
        files: &[
            "crates/control-handlers/src/window_act.rs",
            "crates/control-handlers/src/window_surface.rs",
        ],
        refused: &["lent_host!", ".register(", "register_outside_replay"],
        retired: &["WindowHost", "UiCommand::Window"],
    },
    Converted {
        family: "canvas",
        files: &[
            "crates/control-handlers/src/canvas.rs",
            "crates/control-handlers/src/canvas/owner.rs",
        ],
        refused: &["lent_host!", ".register(", "register_outside_replay"],
        retired: &["CanvasHost", "UiCommand::Canvas"],
    },
    Converted {
        family: "chart_settings",
        files: &[
            "crates/control-handlers/src/chart_settings.rs",
            "crates/control-handlers/src/drawing_autosave.rs",
            "crates/control-handlers/src/layers.rs",
            "crates/control-handlers/src/pane_menu.rs",
        ],
        refused: &[
            "lent_host!",
            ".register(",
            "register_outside_replay",
            "register_typed",
            "register_typed_outside_replay",
            "journal_answer",
        ],
        retired: &["ChartStyleHost", "style_owner"],
    },
    Converted {
        family: "annotate",
        files: &[
            "crates/control-handlers/src/annotate.rs",
            "crates/control-handlers/src/drawing_text.rs",
        ],
        refused: &[
            "lent_host!",
            ".register(",
            "register_outside_replay",
            "register_typed",
            "register_typed_outside_replay",
            "journal_answer",
        ],
        retired: &["AnnotateHost"],
    },
    Converted {
        family: "attention",
        files: &["crates/control-handlers/src/attention.rs"],
        refused: &[
            "lent_host!",
            ".register(",
            "register_outside_replay",
            "register_resolved",
            "register_typed",
        ],
        retired: &[],
    },
    Converted {
        family: "replay",
        files: &["crates/control-handlers/src/replay.rs"],
        refused: &[
            "lent_host!",
            ".register(",
            "register_outside_replay",
            "register_typed",
        ],
        retired: &["ReplayHost"],
    },
    Converted {
        family: "ledger",
        files: &[
            "crates/control-handlers/src/journal_sessions.rs",
            "crates/control-handlers/src/session_reports.rs",
        ],
        refused: &[
            "lent_host!",
            ".register(",
            "register_outside_replay",
            "spec_descriptor",
            "PaperHost",
        ],
        retired: &[],
    },
    Converted {
        family: "history",
        files: &["crates/control-handlers/src/history.rs"],
        refused: &[
            "lent_host!",
            ".register(",
            "register_outside_replay",
            "register_typed",
            "journal_answer",
            "spec_descriptor",
        ],
        retired: &["UiCommand::History"],
    },
    Converted {
        family: "feed_source",
        files: &["crates/control-handlers/src/feed_source.rs"],
        refused: &[
            "lent_host!",
            ".register(",
            "register_outside_replay",
            "register_typed",
            "journal_answer",
            "spec_descriptor",
        ],
        retired: &[],
    },
    Converted {
        family: "strategy_describe",
        files: &["crates/control-handlers/src/strategy_describe.rs"],
        refused: &["lent_host!", ".register(", "register_outside_replay"],
        retired: &["StrategyDescribeHost", "UiCommand::DescribeStrategy"],
    },
    Converted {
        family: "strategy_desk",
        files: &["crates/control-handlers/src/strategy_desk.rs"],
        refused: &["lent_host!", ".register(", "register_outside_replay"],
        retired: &["UiCommand::StrategyDesk"],
    },
    Converted {
        family: "bubble_preset",
        files: &["crates/control-handlers/src/bubble_preset.rs"],
        refused: &[
            "lent_host!",
            ".register(",
            "register_outside_replay",
            "register_typed",
        ],
        retired: &[],
    },
    Converted {
        family: "bubble_save",
        files: &["crates/control-handlers/src/bubble_save.rs"],
        refused: &[
            "lent_host!",
            ".register(",
            "register_outside_replay",
            "register_typed",
        ],
        retired: &[],
    },
    Converted {
        family: "bubble_scale",
        files: &["crates/control-handlers/src/bubble_scale.rs"],
        refused: &[
            "lent_host!",
            ".register(",
            "register_outside_replay",
            "register_typed",
        ],
        retired: &[],
    },
    Converted {
        family: "heatmap_look_set",
        files: &["crates/control-handlers/src/heatmap_look_set.rs"],
        refused: &[
            "lent_host!",
            ".register(",
            "register_outside_replay",
            "register_typed",
        ],
        retired: &[],
    },
    Converted {
        family: "opening_scale",
        files: &["crates/control-handlers/src/opening_scale.rs"],
        refused: &[
            "lent_host!",
            ".register(",
            "register_outside_replay",
            "register_typed",
        ],
        retired: &[],
    },
    Converted {
        family: "price_axis",
        files: &["crates/control-handlers/src/price_axis.rs"],
        refused: &[
            "lent_host!",
            ".register(",
            "register_outside_replay",
            "register_typed",
        ],
        retired: &[],
    },
    Converted {
        family: "time_axis",
        files: &["crates/control-handlers/src/time_axis.rs"],
        refused: &[
            "lent_host!",
            ".register(",
            "register_outside_replay",
            "register_typed",
        ],
        retired: &[],
    },
    Converted {
        family: "tape_fold",
        files: &["crates/control-handlers/src/tape_fold.rs"],
        refused: &[
            "lent_host!",
            ".register(",
            "register_outside_replay",
            "register_typed",
        ],
        retired: &[],
    },
    Converted {
        family: "tape_market_fold",
        files: &["crates/control-handlers/src/tape_market_fold.rs"],
        refused: &[
            "lent_host!",
            ".register(",
            "register_outside_replay",
            "register_typed",
        ],
        retired: &[],
    },
    Converted {
        family: "tape_view_set",
        files: &["crates/control-handlers/src/tape_view_set.rs"],
        refused: &[
            "lent_host!",
            ".register(",
            "register_outside_replay",
            "register_typed",
        ],
        retired: &[],
    },
    Converted {
        family: "drawing_object",
        files: &["crates/control-handlers/src/drawing_object.rs"],
        refused: &[
            "lent_host!",
            ".register(",
            "register_outside_replay",
            "register_typed",
        ],
        retired: &[],
    },
    Converted {
        family: "home_tab",
        files: &["crates/control-handlers/src/home_tab.rs"],
        refused: &[
            "lent_host!",
            ".register(",
            "register_outside_replay",
            "register_typed",
        ],
        retired: &["HomeTabHost"],
    },
    Converted {
        family: "drawing_position",
        files: &["crates/control-handlers/src/drawing_position.rs"],
        refused: &[
            "lent_host!",
            ".register(",
            "register_outside_replay",
            "register_typed",
        ],
        retired: &["DrawingDefaultsHost"],
    },
    Converted {
        family: "native_window",
        files: &["crates/control-handlers/src/native_window.rs"],
        refused: &[
            "lent_host!",
            ".register(",
            "register_outside_replay",
            "register_typed",
        ],
        retired: &[],
    },
    Converted {
        family: "market_palette",
        files: &["crates/control-handlers/src/market_palette.rs"],
        refused: &[
            "lent_host!",
            ".register(",
            "register_outside_replay",
            "register_typed",
            "register_typed_outside_replay",
            "journal_answer",
            "spec_descriptor",
        ],
        retired: &[
            "MarketPaletteHost",
            "UiCommand::ShowMarketPalette",
            "settle_market_palette",
        ],
    },
    Converted {
        family: "market_switch",
        files: &["crates/control-handlers/src/market_switch.rs"],
        refused: &[
            "lent_host!",
            ".register(",
            "register_outside_replay",
            "register_typed",
        ],
        retired: &["SwitchHost"],
    },
    Converted {
        family: "contract_roll",
        files: &[
            "crates/control-handlers/src/contract_roll.rs",
            "crates/control-handlers/src/contract_roll/unlisted.rs",
        ],
        refused: &[
            "lent_host!",
            ".register(",
            "register_outside_replay",
            "register_typed",
        ],
        retired: &[],
    },
    Converted {
        family: "recovery",
        files: &["crates/control-handlers/src/recovery.rs"],
        refused: &[
            "lent_host!",
            ".register(",
            "register_outside_replay",
            "register_typed",
        ],
        retired: &[],
    },
    Converted {
        family: "script_alarms",
        files: &["crates/control-handlers/src/script_alarms.rs"],
        refused: &["lent_host!", ".register("],
        retired: &[],
    },
    Converted {
        family: "pnl_display",
        files: &["crates/control-handlers/src/pnl_display.rs"],
        refused: &["lent_host!", ".register(", "PaperHost"],
        retired: &[],
    },
    // The last untyped doors: what registered a handler by hand, and the host
    // that let a window run a `UiCommand` of any family.
    Converted {
        family: "untyped doors",
        files: &[],
        refused: &[],
        retired: &[
            "register_typed",
            "register_typed_outside_replay",
            "run_typed",
            "run_addressed_pane",
            "journal_answer",
            "UiCommandHost",
            "UiCommandPort",
            "ui_command_host!",
        ],
    },
    // The hand's one entry is `Hand::invoke`: window code that sends an act by
    // hand never reaches past it to `control_action`.
    Converted {
        family: "hand's one entry",
        files: &[
            "crates/ui-egui/src/app/chrome/toolbar.rs",
            "crates/ui-egui/src/app/control_host/app_adapter.rs",
            "crates/ui-egui/src/app/demo_hooks.rs",
            "crates/ui-egui/src/app/drawing_magnet.rs",
            "crates/ui-egui/src/app/frame_calls.rs",
            "crates/ui-egui/src/app/launch_hooks/native.rs",
            "crates/ui-egui/src/app/menu_bar.rs",
        ],
        refused: &[".control_action("],
        retired: &[
            "HandIndicator",
            "agent_action",
            "hand_calls::run",
            "hand_calls::toolbar",
            "hand_calls::deal_recording",
        ],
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
            "register_outside_replay",
            "register_typed",
            "register_typed_outside_replay",
            "register_resolved",
            "register_resolved_outside_replay",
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

/// Each token's count across the production tree today, in [`TOKENS`]
/// order; an error naming every path that could not be read, never a
/// smaller count.
pub fn inventory(root: &Path) -> Result<Vec<(String, usize)>, Unmeasured> {
    let (mut found, mut missed) = (Vec::new(), Vec::new());
    lex::files(root, "crates", &mut found, &mut missed);
    let mut counts: BTreeMap<&str, usize> = TOKENS.iter().map(|t| (t.label, 0)).collect();
    for relative in &found {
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
            *counts.get_mut(token.label).unwrap() += (token.count)(&text);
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

/// Every `.rs` file under `dir`, test files included, sorted.
fn all_sources(root: &Path, dir: &str, found: &mut Vec<String>) -> Result<(), GuardError> {
    let entries = fs::read_dir(root.join(dir))
        .map_err(|error| GuardError::located(dir, format!("unreadable directory: {error}")))?;
    let mut names = Vec::new();
    for entry in entries {
        let entry = entry
            .map_err(|error| GuardError::located(dir, format!("unreadable entry: {error}")))?;
        names.push(entry.file_name().to_string_lossy().into_owned());
    }
    names.sort();
    for name in names {
        let path = format!("{dir}/{name}");
        if root.join(&path).is_dir() {
            if name != "target" {
                all_sources(root, &path, found)?;
            }
        } else if name.ends_with(".rs") {
            found.push(path);
        }
    }
    Ok(())
}

/// The finished ways one file's production code uses past what it may hold.
fn held_in(relative: &str, source: &str) -> Vec<Finding> {
    if lex::is_test_file(relative) {
        return Vec::new();
    }
    let text = lex::production(source);
    let over = |way: &Finished| {
        let token = TOKENS.iter().find(|token| token.label == way.label)?;
        if !relative.starts_with(token.under) || token.except == Some(relative) {
            return None;
        }
        let allowed = (way.except).map_or(0, |(file, most)| most * usize::from(file == relative));
        let count = (token.count)(&text);
        let line = format!(
            "  {relative}: {count} {}, a finished way of docking ({allowed} allowed here)",
            way.label
        );
        (count > allowed).then(|| Finding::new(line, FINISHED_REMEDY))
    };
    FINISHED.iter().filter_map(over).collect()
}

/// The bans one file breaks: a converted family's refused tokens in its
/// production code, and any family's retired tokens anywhere in it.
fn banned_in(root: &Path, relative: &str) -> Vec<Finding> {
    let Ok(source) = fs::read_to_string(root.join(relative)) else {
        let line = format!("  {relative}: unreadable");
        return vec![Finding::new(line, UNMEASURED_REMEDY)];
    };
    let mut findings = held_in(relative, &source);
    for family in CONVERTED
        .iter()
        .filter(|family| family.files.contains(&relative))
    {
        let text = lex::production(&source);
        for token in family.refused {
            let count = occurrences(&text, token).count();
            if count > 0 {
                findings.push(Finding::new(
                    format!(
                        "  {relative}: {count} `{token}` in the converted {} family",
                        family.family
                    ),
                    CONVERTED_REMEDY,
                ));
            }
        }
    }
    let chars: Vec<char> = source.chars().collect();
    let text: String = lex::mask(&chars).into_iter().collect();
    for family in CONVERTED {
        for token in family.retired {
            let count = occurrences(text.as_bytes(), token).count();
            if count > 0 {
                findings.push(Finding::new(
                    format!(
                        "  {relative}: {count} `{token}`, retired with the {} family",
                        family.family
                    ),
                    CONVERTED_REMEDY,
                ));
            }
        }
    }
    findings
}

/// Every converted family's ban over the whole tree, tests included, and a
/// listed file that is gone: a rename must carry its row along.
pub fn converted(root: &Path) -> Vec<Finding> {
    let mut findings: Vec<Finding> = CONVERTED
        .iter()
        .flat_map(|family| family.files.iter().map(move |file| (family, file)))
        .filter(|(_, file)| !root.join(file).is_file())
        .map(|(family, file)| {
            let line = format!("  {file}: the {} family's file is gone", family.family);
            Finding::new(line, CONVERTED_REMEDY)
        })
        .collect();
    let mut sources = Vec::new();
    if let Err(error) = all_sources(root, "crates", &mut sources) {
        findings.push(Finding::new(format!("  {error}"), UNMEASURED_REMEDY));
        return findings;
    }
    for relative in sources {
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

/// The counts against their recorded ceilings and budget, then every
/// converted family's ban.
pub fn check(root: &Path) -> Vec<Finding> {
    let mut findings = rationed(root);
    findings.extend(converted(root));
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
