//! What saving a tab's edits does to its workspace, counted for the question
//! that offers the save: what it takes out, puts in and changes.

use crate::script_library::{script_title, twin_name};
use quantick_workspace::indicator_document::{SavedIndicator, SavedKind};
use quantick_workspace::workspace_recipe::{PANES_CHANGE, WorkspaceRecipe};

/// An indicator by the name the trader knows, and the panes it moved on, by
/// place in [`WorkspaceRecipe::panes`].
pub type OnPanes = (String, Vec<usize>);

/// Empty where the question names no saved workspace a save would change.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SaveEffects {
    pub closed_panes: usize,
    pub opened_panes: usize,
    pub removed: Vec<OnPanes>,
    pub added: Vec<OnPanes>,
    pub changed: Vec<OnPanes>,
    /// Everything else that moved, as
    /// [`WorkspaceRecipe::arrangement_changes_from`] names it.
    pub other: Vec<String>,
}

impl SaveEffects {
    /// What writing `held` over `saved` does, pane by pane. A retired
    /// built-in and its twin are one indicator.
    #[must_use]
    pub fn of(held: &WorkspaceRecipe, saved: &WorkspaceRecipe) -> Self {
        let (now, was) = (held.shown_panes(), saved.shown_panes());
        // A pane only one side has is told as opened or closed, not as a
        // change of layers or timeframe.
        let both = held.panes.len().min(saved.panes.len());
        let shared = |recipe: &WorkspaceRecipe| {
            let mut recipe = recipe.clone();
            recipe.panes.truncate(both);
            recipe
        };
        let mut effects = Self {
            closed_panes: was.saturating_sub(now),
            opened_panes: now.saturating_sub(was),
            other: shared(held).arrangement_changes_from(&shared(saved)),
            ..Self::default()
        };
        if now != was {
            effects.other.retain(|word| word != PANES_CHANGE);
        }
        for pane in 0..held.panes.len().max(saved.panes.len()) {
            let (now, was) = (held.for_pane(pane).0, saved.for_pane(pane).0);
            let mut seen = Vec::new();
            for kind in was.iter().chain(now).map(|one| &one.kind) {
                if seen.contains(&stable_name(kind)) {
                    continue;
                }
                seen.push(stable_name(kind));
                let (held, saved) = (of_kind(now, kind), of_kind(was, kind));
                let list = match held.len().cmp(&saved.len()) {
                    std::cmp::Ordering::Less => &mut effects.removed,
                    std::cmp::Ordering::Greater => &mut effects.added,
                    std::cmp::Ordering::Equal if same_settings(&held, &saved) => continue,
                    std::cmp::Ordering::Equal => &mut effects.changed,
                };
                let name = title(kind);
                match list.iter_mut().find(|(listed, _)| *listed == name) {
                    Some((_, panes)) if panes.last() == Some(&pane) => {}
                    Some((_, panes)) => panes.push(pane),
                    None => list.push((name, vec![pane])),
                }
            }
        }
        effects
    }

    /// Whether the save takes out something the workspace holds.
    #[must_use]
    pub fn removes(&self) -> bool {
        self.closed_panes > 0 || !self.removed.is_empty()
    }
}

/// The name `kind` is stored under today.
fn stable_name(kind: &SavedKind) -> (bool, &str) {
    match kind {
        SavedKind::Native { id } => (true, id),
        SavedKind::Script { name } => (false, twin_name(name)),
    }
}

fn of_kind<'a>(set: &'a [SavedIndicator], kind: &SavedKind) -> Vec<&'a SavedIndicator> {
    (set.iter())
        .filter(|one| stable_name(&one.kind) == stable_name(kind))
        .collect()
}

fn same_settings(held: &[&SavedIndicator], saved: &[&SavedIndicator]) -> bool {
    held.iter().zip(saved).all(|(held, saved)| {
        let renamed = SavedIndicator {
            kind: held.kind.clone(),
            ..(*saved).clone()
        };
        **held == renamed
    })
}

/// The name the chart's legend shows, without the mark a script twin of a
/// native carries.
fn title(kind: &SavedKind) -> String {
    match kind {
        SavedKind::Native { .. } => kind.display_name(),
        SavedKind::Script { name } => {
            let title = script_title(twin_name(name));
            title.strip_suffix(" (script)").unwrap_or(&title).to_owned()
        }
    }
}

#[cfg(test)]
#[path = "save_effects_tests.rs"]
mod save_effects_tests;
