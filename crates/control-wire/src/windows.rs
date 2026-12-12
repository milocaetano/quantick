//! Windows: the registry of the windows a menu row, a call and a harness hook
//! open.
//!
//! Contract: each window is one static [`Window`] row of [`WINDOWS`]. The menu
//! rows, `WindowAct::Open`, `window.open` and
//! `QUANTICK_WINDOW` are generic over the table; the host's one `Open` arm
//! records the id, and the window's painter takes it. A new window is a new
//! row plus that painter. Owner: this crate, beside the window menu; the acts
//! are `quantick-control-handlers`' `window_act`.

/// A stretch of the `⋮` menu the table's windows are listed in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MenuSection {
    Root,
    Workspace,
    Panels,
    Help,
}

/// One window a row, a call or a hook opens.
#[derive(Debug, PartialEq, Eq)]
pub struct Window {
    /// Stable id: `window.open`'s `id` and the harness hook's token.
    pub id: &'static str,
    pub label: &'static str,
    pub hover: Option<&'static str>,
    /// Where its row is listed, in table order within each section.
    pub sections: &'static [MenuSection],
    /// The behaviour id the row names in the operability table; where it is
    /// also a registered call, that call is an alias of `window.open`.
    pub capability_id: &'static str,
}

pub const REPLAY_BROWSER: &str = "replay_browser";
pub const REPLAY_FORMAT_HELP: &str = "replay_format_help";
pub const DISCIPLINE: &str = "discipline";
pub const KEYBOARD_SHORTCUTS: &str = "keyboard_shortcuts";
pub const ABOUT_WORKSPACES: &str = "about_workspaces";
pub const ABOUT_QUANTICK: &str = "about_quantick";

use MenuSection::{Help, Panels, Root, Workspace};

const HELP: &str = "window.help.open";

const fn window(
    id: &'static str,
    label: &'static str,
    sections: &'static [MenuSection],
    capability_id: &'static str,
) -> Window {
    let hover = None;
    Window {
        id,
        label,
        hover,
        sections,
        capability_id,
    }
}

/// Every window, in menu order.
pub static WINDOWS: &[Window] = &[
    window(
        REPLAY_BROWSER,
        "Market Replay\u{2026}",
        &[Root],
        "replay.browser.open",
    ),
    Window {
        hover: Some(
            "The trading lock's rules, from the next session; open even while every rule is off",
        ),
        ..window(
            DISCIPLINE,
            "Discipline rules\u{2026}",
            &[Panels],
            "trade.lock.rules.edit",
        )
    },
    window(
        KEYBOARD_SHORTCUTS,
        "Keyboard shortcuts\u{2026}",
        &[Help],
        HELP,
    ),
    window(
        REPLAY_FORMAT_HELP,
        "Replay file format\u{2026}",
        &[Help],
        "replay.format_help.open",
    ),
    window(
        ABOUT_WORKSPACES,
        "About workspaces\u{2026}",
        &[Workspace, Help],
        HELP,
    ),
    window(ABOUT_QUANTICK, "About quantick", &[Help], HELP),
];

/// The window `id` names, if `windows` holds one.
#[must_use]
pub fn find<'a>(id: &str, windows: &'a [Window]) -> Option<&'a Window> {
    windows.iter().find(|window| window.id == id)
}

/// The windows listed in `section`, in table order.
pub fn in_section(windows: &[Window], section: MenuSection) -> impl Iterator<Item = &Window> {
    (windows.iter()).filter(move |window| window.sections.contains(&section))
}

/// The ids `windows` holds, comma-separated, for a refusal to name.
#[must_use]
pub fn known_ids(windows: &[Window]) -> String {
    let ids: Vec<_> = windows.iter().map(|window| window.id).collect();
    ids.join(", ")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids_are_unique() {
        let mut ids: Vec<_> = WINDOWS.iter().map(|window| window.id).collect();
        ids.sort_unstable();
        ids.dedup();
        assert_eq!(ids.len(), WINDOWS.len(), "one row per id");
    }

    #[test]
    fn every_window_names_a_behaviour_of_the_table() {
        use crate::ui_behaviours::FAMILIES;
        for window in WINDOWS {
            assert!(
                (FAMILIES.iter().flat_map(|rows| rows.iter()))
                    .any(|known| known.id == window.capability_id),
                "{} names {}",
                window.id,
                window.capability_id
            );
        }
    }
}
