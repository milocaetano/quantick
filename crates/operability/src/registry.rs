//! What the row table needs from this crate: the join, and the lists that are
//! not rows.
//!
//! The rows themselves live one file per family under
//! `quantick_control_handlers::wire::ui_behaviours`, in the crate that registers
//! the capabilities they name. That module joins them with [`flatten`], in the
//! order the matrix renders.

use super::{Source, UiBehaviour};

/// Behaviours nothing refuses and nothing performs yet, by group.
///
/// Every one of these cites the same issue on purpose: the matrix is the
/// enumeration, and thirty stub issues would put that list in two places. The
/// text differs so a reader sees what each group is actually missing.
pub const PENDING_ISSUE: &str = "https://github.com/milocaetano/quantick/issues/401";

/// How many rows the declared families hold between them.
pub const fn total(families: &[&[UiBehaviour]]) -> usize {
    let mut counted = 0;
    let mut family = 0;
    while family < families.len() {
        counted += families[family].len();
        family += 1;
    }
    counted
}

/// The declared families as one table, at compile time.
///
/// The seed row is the first family's first, so a family declared empty and
/// listed first fails compilation rather than silently shortening the table.
pub const fn flatten<const N: usize>(families: &[&[UiBehaviour]]) -> [UiBehaviour; N] {
    assert!(
        N == total(families),
        "the joined table is as long as the declared families, and no longer"
    );
    let mut joined = [families[0][0]; N];
    let mut next = 0;
    let mut family = 0;
    while family < families.len() {
        let rows = families[family];
        let mut row = 0;
        while row < rows.len() {
            joined[next] = rows[row];
            next += 1;
            row += 1;
        }
        family += 1;
    }
    joined
}

/// Registry entries that are deliberately **not** behaviours.
///
/// The `super::drift` guard demands a row for every registered entry, and
/// these are the entries where a row would be a lie: a submenu that holds
/// other entries and performs nothing itself, a hook that opens a menu so a
/// capture can photograph it, a "nothing was clicked" enum variant.
///
/// Each carries its reason, for the same reason `hooks::NOT_HOOKS` does: an
/// allowlist is how a parity guard is quietly defeated, and a reader who
/// disagrees with an entry needs something to disagree with.
pub const NOT_A_BEHAVIOUR: &[(Source, &str, &str)] = &[
    (
        Source::MenuEntry,
        "Help",
        "a submenu of the window menu; it holds entries and performs nothing",
    ),
    (
        Source::MenuEntry,
        "Panels",
        "a submenu of the window menu; it holds entries and performs nothing",
    ),
    (
        Source::MenuEntry,
        "Desk",
        "a submenu of the window menu; it holds entries and performs nothing",
    ),
    (
        Source::MenuEntry,
        "Layouts",
        "a submenu holding the layout tabs and the three edits the strip's own menu holds; \
         each of those is a row of its own",
    ),
    (
        Source::RailTool,
        "Drawing",
        "the rail's slot for the drawing registry rather than a tool of its own; every drawing tool behind it is a `tool.*` row",
    ),
    (
        Source::NoticeAction,
        "None",
        "the feed notice's \"nothing was clicked\" variant: an absence, not a behaviour",
    ),
    (
        Source::ScriptedMenu,
        "window",
        "a capture hook that opens the window menu so a screenshot can see it. It performs \
         nothing the menu's own entries do not",
    ),
    (
        Source::ScriptedMenu,
        "history",
        "a capture hook that opens the toolbar's history caret. The behaviour behind it is \
         `history.reach.set`",
    ),
    (
        Source::ScriptedMenu,
        "theme",
        "a capture hook opening the native Theme menu; appearance.apply owns its choices",
    ),
    (
        Source::ScriptedMenu,
        "theme-dark",
        "a scripted native Dark click; appearance.apply owns the same publication",
    ),
    (
        Source::ScriptedMenu,
        "theme-light",
        "a scripted native Light click; appearance.apply owns the same publication",
    ),
];
