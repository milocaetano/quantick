//! What saving a tab's edits does to its workspace, counted for the question
//! that offers the save: what it takes out, puts in and changes.

use crate::script_library::{script_title, twin_name};
use quantick_workspace::canvas::{PaneKind, PaneSlot, time_slots};
use quantick_workspace::indicator_document::{SavedIndicator, SavedKind};
use quantick_workspace::workspace_recipe::{PANES_CHANGE, PaneRecipe, WorkspaceRecipe};

/// An indicator by the name the trader knows, and the panes it moved on, by
/// place among those both sides show: the flow pane first.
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
    /// built-in and its twin are one indicator. A pane only one side has is
    /// told as opened or closed, never as a change of what it holds.
    #[must_use]
    pub fn of(held: &WorkspaceRecipe, saved: &WorkspaceRecipe) -> Self {
        let pairs = Pairs::of(held, saved);
        let mut effects = Self {
            closed_panes: pairs.closed,
            opened_panes: pairs.opened,
            other: pairs.held.arrangement_changes_from(&pairs.saved),
            ..Self::default()
        };
        if pairs.closed + pairs.opened > 0 {
            effects.other.retain(|word| word != PANES_CHANGE);
        }
        let mut reordered = false;
        for (pane, (held, saved)) in (pairs.held.panes.iter().zip(&pairs.saved.panes)).enumerate() {
            let (now, was) = (current(&held.indicators), current(&saved.indicators));
            let (mut gone, mut new) = (was.clone(), now.clone());
            gone.retain(|one| match new.iter().position(|other| other == one) {
                Some(at) => {
                    new.remove(at);
                    false
                }
                None => true,
            });
            reordered |= gone.is_empty() && new.is_empty() && now != was;
            // What is left of one kind on both sides is that one retuned.
            gone.retain(
                |one| match new.iter().position(|other| other.kind == one.kind) {
                    Some(at) => {
                        new.remove(at);
                        note(&mut effects.changed, &one.kind, pane);
                        false
                    }
                    None => true,
                },
            );
            for one in &gone {
                note(&mut effects.removed, &one.kind, pane);
            }
            for one in &new {
                note(&mut effects.added, &one.kind, pane);
            }
        }
        if reordered {
            effects.other.push("indicator order".to_owned());
        }
        effects
    }

    /// Whether the save takes out something the workspace holds.
    #[must_use]
    pub fn removes(&self) -> bool {
        self.closed_panes > 0 || !self.removed.is_empty()
    }
}

/// A time chart's canvas slot and what a recipe keeps for it.
type Chart = (PaneSlot, PaneRecipe);

/// Two recipes cut to the panes both show, each at the same place in both.
struct Pairs {
    held: WorkspaceRecipe,
    saved: WorkspaceRecipe,
    closed: usize,
    opened: usize,
}

impl Pairs {
    /// A time chart is the same one by its canvas slot, or, where a layout
    /// picked again numbered it anew, by holding the same. The flow pane is
    /// the first of both, on screen or not.
    fn of(held: &WorkspaceRecipe, saved: &WorkspaceRecipe) -> Self {
        let charts = |recipe: &WorkspaceRecipe| -> Vec<Chart> {
            let context = recipe.context_panes().iter().cloned();
            (time_slots(&recipe.canvas_state()).into_iter())
                .zip(context.chain(std::iter::repeat_with(PaneRecipe::default)))
                .collect()
        };
        let flows = |recipe: &WorkspaceRecipe| {
            let panes = recipe.canvas_state().panes();
            (panes.iter().filter(|(_, kind, _)| *kind == PaneKind::Flow)).count()
        };
        let flow = |recipe: &WorkspaceRecipe| recipe.panes.first().cloned().unwrap_or_default();
        let (mut now, mut was) = (charts(held), charts(saved));
        let mut both = vec![(flow(held), flow(saved))];
        let same: [fn(&Chart, &Chart) -> bool; 2] =
            [|now, was| now.0 == was.0, |now, was| now.1 == was.1];
        for same in same {
            was.retain(|chart| match now.iter().position(|one| same(one, chart)) {
                Some(at) => {
                    both.push((now.remove(at).1, chart.1.clone()));
                    false
                }
                None => true,
            });
        }
        let (shown, kept) = (flows(held), flows(saved));
        let (held_panes, saved_panes) = both.into_iter().unzip();
        let with = |recipe: &WorkspaceRecipe, panes| WorkspaceRecipe {
            panes,
            ..recipe.clone()
        };
        Self {
            held: with(held, held_panes),
            saved: with(saved, saved_panes),
            closed: was.len() + kept.saturating_sub(shown),
            opened: now.len() + shown.saturating_sub(kept),
        }
    }
}

/// `set` with each script under the name it is stored under today.
fn current(set: &[SavedIndicator]) -> Vec<SavedIndicator> {
    let mut set = set.to_vec();
    for one in &mut set {
        if let SavedKind::Script { name } = &mut one.kind {
            *name = twin_name(name).to_owned();
        }
    }
    set
}

/// Count `kind` on `pane`, once for all of its name there.
fn note(list: &mut Vec<OnPanes>, kind: &SavedKind, pane: usize) {
    let name = title(kind);
    match list.iter_mut().find(|(listed, _)| *listed == name) {
        Some((_, panes)) if panes.last() == Some(&pane) => {}
        Some((_, panes)) => panes.push(pane),
        None => list.push((name, vec![pane])),
    }
}

/// The name the indicator list shows, without the mark a script twin of a
/// native carries.
fn title(kind: &SavedKind) -> String {
    match kind {
        SavedKind::Native { .. } => kind.display_name(),
        SavedKind::Script { name } => {
            let title = script_title(name);
            title.strip_suffix(" (script)").unwrap_or(&title).to_owned()
        }
    }
}

#[cfg(test)]
#[path = "save_effects_tests.rs"]
mod save_effects_tests;
