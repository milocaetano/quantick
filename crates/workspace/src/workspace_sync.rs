//! How the window keeps its tabs and the workspace book in step.
//!
//! The book holds what a tab should show; the window holds what it does show.
//! These are the decisions between the two: how a tab joins the book, which
//! recipe is still on its way to a tab whose panes are not built yet, and whether
//! what a tab shows now is an edit. Headless: the window reads its panes and
//! carries out the answers.
use crate::layout_commit::LAYOUTS_SAVE_DEBOUNCE;
use crate::workspace_recipe::WorkspaceRecipe;
use std::collections::BTreeMap;
use std::time::{Duration, Instant};

/// How long a tab's edits stay quiet before autosave writes them through: the
/// layouts file's debounce, so a drag writes once.
pub const AUTOSAVE_QUIET: Duration = LAYOUTS_SAVE_DEBOUNCE;

/// Keep in `edit` a layer the copy names, or one that moved since the recipe
/// settled. The rest stay open.
fn keep_named_layers(
    edit: &mut BTreeMap<String, bool>,
    copy: Option<&BTreeMap<String, bool>>,
    baseline: Option<&BTreeMap<String, bool>>,
) {
    edit.retain(|layer, on| {
        copy.is_some_and(|copy| copy.contains_key(layer))
            || baseline.and_then(|baseline| baseline.get(layer)) != Some(&*on)
    });
}

/// How a tab the window holds joins the book.
#[derive(Debug, Clone, PartialEq)]
pub enum TabAdoption {
    /// The book already holds it.
    Held,
    /// A desk brought it back on this workspace, with any copy it kept.
    Restore {
        workspace: String,
        copy: Option<Box<WorkspaceRecipe>>,
    },
    /// A first run, or a desk from before workspaces: its recipe is what it shows.
    Seed,
    /// A new tab: it opens on `Default`.
    OnDefault,
}

/// A recipe on its way to a tab.
#[derive(Debug, Clone, PartialEq)]
struct PendingRecipe {
    recipe: WorkspaceRecipe,
    canvas_done: bool,
    /// The trader asked for these sets by name: a discard, or its undo.
    told: bool,
}

/// What the window last read off a tab.
#[derive(Debug, Clone, PartialEq)]
struct SeenTab {
    /// As the tab stood when a recipe last settled on it.
    baseline: WorkspaceRecipe,
    last: WorkspaceRecipe,
    /// The window's cheap change signal when `last` was read.
    signal: Option<u64>,
    /// The workspace the tab settled on, once told.
    on: Option<String>,
}

/// The window's side of the book, kept apart from the recipes: none of it is
/// saved.
#[derive(Debug, Default)]
pub struct TabRecipeSync {
    arrivals: BTreeMap<u64, (Option<String>, Option<WorkspaceRecipe>)>,
    pending: BTreeMap<u64, PendingRecipe>,
    seen: BTreeMap<u64, SeenTab>,
    first_pass_done: bool,
    watch: usize,
    /// When each tab's copy last changed, while autosave has not written it.
    edited: BTreeMap<u64, Instant>,
}

impl TabRecipeSync {
    /// A desk restored this tab with these saved fields.
    pub fn arrive(&mut self, tab: u64, workspace: Option<String>, copy: Option<WorkspaceRecipe>) {
        self.arrivals.insert(tab, (workspace, copy));
    }

    /// A new tab is to join `workspace` when the book adopts it; `None`
    /// leaves it to join Default the way every new tab does.
    pub fn join(&mut self, tab: u64, workspace: Option<String>) {
        if workspace.is_some() {
            self.arrive(tab, workspace, None);
        }
    }

    /// The tabs a desk's word puts on a workspace, still to be read, by id.
    pub fn arriving(&self) -> impl Iterator<Item = (u64, &str)> + Clone {
        (self.arrivals.iter())
            .filter_map(|(tab, (workspace, _))| Some((*tab, workspace.as_deref()?)))
    }

    /// What the tab showed when it was last read.
    #[must_use]
    pub fn shown(&self, tab: u64) -> Option<&WorkspaceRecipe> {
        self.seen.get(&tab).map(|seen| &seen.last)
    }

    /// The tab was read again, showing `live` with change signal `signal`,
    /// and that is no edit: a landing on another tab repainted it.
    pub fn reread(&mut self, tab: u64, live: WorkspaceRecipe, signal: u64) {
        if let Some(seen) = self.seen.get_mut(&tab) {
            seen.last = live;
            seen.signal = Some(signal);
        }
    }

    /// Whether a desk's word on this tab is still to be read.
    #[must_use]
    pub fn has_arrival(&self, tab: u64) -> bool {
        self.arrivals.contains_key(&tab)
    }

    /// How this tab joins the book. `held`: the book has it already. `unused`:
    /// the book has never held a workspace but `Default`, so tabs open before
    /// the first pass ended are the first run's; with a used book they are new.
    pub fn adoption(&mut self, tab: u64, held: bool, unused: bool) -> TabAdoption {
        if let Some((workspace, copy)) = self.arrivals.remove(&tab) {
            return match workspace {
                Some(workspace) => TabAdoption::Restore {
                    workspace,
                    copy: copy.map(Box::new),
                },
                None if held => TabAdoption::Held,
                None => TabAdoption::Seed,
            };
        }
        if held {
            TabAdoption::Held
        } else if !self.first_pass_done && unused {
            TabAdoption::Seed
        } else {
            TabAdoption::OnDefault
        }
    }

    /// Every tab open at launch has joined; a tab from here on is a new one.
    pub fn finish_first_pass(&mut self) {
        self.first_pass_done = true;
    }

    /// Put `recipe` on its way to `tab`, replacing one still on its way.
    pub fn queue(&mut self, tab: u64, recipe: WorkspaceRecipe) {
        self.queue_as(tab, recipe, false);
    }

    /// [`Self::queue`], `told` as
    /// [`crate::session::LayoutSession::landing_sets`] reads it.
    pub fn queue_as(&mut self, tab: u64, recipe: WorkspaceRecipe, told: bool) {
        self.pending.insert(
            tab,
            PendingRecipe {
                recipe,
                canvas_done: false,
                told,
            },
        );
    }

    /// Whether the recipe on its way to `tab` is the trader's own word.
    #[must_use]
    pub fn is_told(&self, tab: u64) -> bool {
        self.pending.get(&tab).is_some_and(|pending| pending.told)
    }

    #[must_use]
    pub fn pending_tabs(&self) -> Vec<u64> {
        self.pending.keys().copied().collect()
    }

    #[must_use]
    pub fn is_pending(&self, tab: u64) -> bool {
        self.pending.contains_key(&tab)
    }

    #[must_use]
    pub fn pending_recipe(&self, tab: u64) -> Option<&WorkspaceRecipe> {
        self.pending.get(&tab).map(|pending| &pending.recipe)
    }

    /// The recipe whose canvas is due, once: the panes it asks for arrive a
    /// frame later, and the canvas must not be laid twice while they do.
    pub fn take_canvas(&mut self, tab: u64) -> Option<WorkspaceRecipe> {
        let pending = self.pending.get_mut(&tab)?;
        if pending.canvas_done {
            return None;
        }
        pending.canvas_done = true;
        Some(pending.recipe.clone())
    }

    /// The tab's panes stand: the recipe has arrived.
    pub fn finish(&mut self, tab: u64) -> Option<WorkspaceRecipe> {
        self.pending.remove(&tab).map(|pending| pending.recipe)
    }

    /// What the tab shows now that a recipe settled on it. A pane may clamp what
    /// it was told, so this, not the recipe, is what a later edit is told from.
    pub fn settle(&mut self, tab: u64, live: WorkspaceRecipe) {
        self.seen.insert(
            tab,
            SeenTab {
                baseline: live.clone(),
                last: live,
                signal: None,
                on: None,
            },
        );
    }

    /// The tab settled on `workspace`.
    pub fn settled_on(&mut self, tab: u64, workspace: &str) {
        if let Some(seen) = self.seen.get_mut(&tab) {
            seen.on = Some(workspace.to_owned());
        }
    }

    /// Whether the tab's panes stand where `workspace` puts them: it settled
    /// there, or was never told where it settled. A tab moved to another
    /// workspace shows another workspace's sets until its recipe lands.
    #[must_use]
    pub fn stands_on(&self, tab: u64, workspace: Option<&str>) -> bool {
        let on = self.seen.get(&tab).and_then(|seen| seen.on.as_deref());
        on.is_none_or(|on| Some(on) == workspace)
    }

    /// Whether a recipe has settled on this tab since it joined.
    #[must_use]
    pub fn is_settled(&self, tab: u64) -> bool {
        self.seen.contains_key(&tab)
    }

    /// Whether the window's change signal for this tab still reads as it did
    /// when the tab was last read: nothing a recipe holds can have moved, so
    /// the frame builds no recipe for it.
    #[must_use]
    pub fn is_quiet(&self, tab: u64, signal: u64) -> bool {
        self.seen
            .get(&tab)
            .is_some_and(|seen| seen.signal == Some(signal))
    }

    /// The signal the tab read as when it was last read.
    pub fn note_signal(&mut self, tab: u64, signal: u64) {
        if let Some(seen) = self.seen.get_mut(&tab) {
            seen.signal = Some(signal);
        }
    }

    /// What the tab shows now, against its held `copy`: the copy to record if
    /// that is an edit. A layer or a pane setting the copy leaves open stays
    /// open while it reads as it did when the recipe settled.
    pub fn observe(
        &mut self,
        tab: u64,
        live: WorkspaceRecipe,
        copy: &WorkspaceRecipe,
    ) -> Option<WorkspaceRecipe> {
        let Some(seen) = self.seen.get_mut(&tab) else {
            self.settle(tab, live);
            return None;
        };
        if seen.last == live {
            return None;
        }
        seen.last = live.clone();
        let mut edit = live;
        let baseline = &seen.baseline;
        for (index, pane) in edit.panes.iter_mut().enumerate() {
            let (kept, base) = (copy.panes.get(index), baseline.panes.get(index));
            keep_named_layers(
                &mut pane.layers,
                kept.map(|pane| &pane.layers),
                base.map(|pane| &pane.layers),
            );
            // A recipe saved before workspaces kept bar rules holds none: the
            // tab's own rule is no edit until the trader moves it.
            let unmoved = base.map(|pane| &pane.bars) == Some(&pane.bars);
            if kept.is_none_or(|pane| pane.bars.is_none()) && unmoved {
                pane.bars = None;
            }
            pane.settings.retain(|id, value| {
                kept.is_some_and(|pane| pane.settings.contains_key(id))
                    || base.and_then(|pane| pane.settings.get(id)) != Some(value)
            });
        }
        (edit != *copy).then_some(edit)
    }

    /// The tab closed.
    pub fn forget(&mut self, tab: u64) {
        self.arrivals.remove(&tab);
        self.pending.remove(&tab);
        self.seen.remove(&tab);
        self.edited.remove(&tab);
    }

    /// A store reloaded under the window: recipes in flight were the old book's.
    pub fn restart(&mut self) {
        self.pending.clear();
        self.seen.clear();
        self.edited.clear();
    }

    /// The tab's copy changed at `now`: the quiet second starts again.
    pub fn note_edit(&mut self, tab: u64, now: Instant) {
        self.edited.insert(tab, now);
    }

    /// A write to retry: due a quiet second after `now`, unless an edit already
    /// waits, whose own clock stands. A retry that fails again is armed anew,
    /// so a failing disk is tried once a second, never per frame.
    pub fn arm(&mut self, tab: u64, now: Instant) {
        self.edited.entry(tab).or_insert(now);
    }

    /// The tabs whose last edit has stood [`AUTOSAVE_QUIET`] by `now`, in id
    /// order, taken: each is written through once.
    pub fn take_due(&mut self, now: Instant) -> Vec<u64> {
        let due: Vec<u64> = self
            .edited
            .iter()
            .filter(|(_, at)| now.saturating_duration_since(**at) >= AUTOSAVE_QUIET)
            .map(|(tab, _)| *tab)
            .collect();
        for tab in &due {
            self.edited.remove(tab);
        }
        due
    }

    /// Which background tab is read this frame, one per frame in turn: the
    /// active tab is read every frame, and only a control call edits another.
    pub fn next_watch(&mut self, tabs: &[u64], active: u64) -> Option<u64> {
        let others = tabs.iter().filter(|tab| **tab != active).count();
        if others == 0 {
            return None;
        }
        self.watch = (self.watch + 1) % others;
        tabs.iter()
            .copied()
            .filter(|tab| *tab != active)
            .nth(self.watch)
    }
}

#[cfg(test)]
#[path = "workspace_sync_tests.rs"]
mod workspace_sync_tests;
